//! `ledgermind-mcp` — stdio MCP server exposing the copilot tool registry.
//!
//! Configure an agentic harness (Claude Desktop, Cursor, a custom runner)
//! with this binary and it gains the same scope-checked, audited tools the
//! REST perimeter exposes — `submit_journal_entry`, `post_taxed_entry`,
//! `extract_document_text`, reconciliation delegates, and friends.
//!
//! Two modes, selected per data dir:
//!
//! * **Proxy** — when `<data>/server.json` names a live `ledgermind-local`
//!   (or desktop) server, frames forward to its `POST /mcp` so the MCP peer
//!   never holds a second Postgres engine against the same data dir.
//! * **Standalone** — otherwise this process boots the embedded runtime
//!   itself (`local::boot`), dispatches in-process, and stops the engine on
//!   stdin EOF.
//!
//! Frames are newline-delimited JSON-RPC 2.0 on stdin/stdout. All logging
//! goes to stderr — stdout is the protocol channel.

use core_lib::local;
use core_lib::mcp;

fn log(msg: impl std::fmt::Display) {
    eprintln!("[ledgermind-mcp] {msg}");
}

/// Read `server.json` and probe `/health` — a stale file from a crashed
/// server must not send frames to a dead (or pid-reused) port.
async fn running_server_origin(
    client: &reqwest::Client,
    data_dir: &std::path::Path,
) -> Option<String> {
    let raw = std::fs::read_to_string(data_dir.join("server.json")).ok()?;
    let meta: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let origin = meta.get("origin").and_then(|v| v.as_str())?.to_string();
    let healthy = client
        .get(format!("{origin}/health"))
        .timeout(std::time::Duration::from_secs(2))
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false);
    healthy.then_some(origin)
}

/// The secret a running server published for local tools: the MCP secret (MCP
/// access turned on in the desktop app) or a headless server's launch secret.
fn published_secret(data_dir: &std::path::Path) -> Option<String> {
    [local::launch::MCP_SECRET_FILE, local::launch::LAUNCH_FILE]
        .iter()
        .find_map(|name| std::fs::read_to_string(data_dir.join(name)).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Mint an MCP token from the running server — `POST /mcp` is bearer-gated and
/// the token it hands out opens nothing else.
async fn mint_session(client: &reqwest::Client, origin: &str, secret: &str) -> Option<String> {
    let response = client
        .post(format!("{origin}/api/v1/local/mcp-session"))
        .header(local::launch::LAUNCH_HEADER, secret)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let value = response.json::<serde_json::Value>().await.ok()?;
    value
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

/// Forward one JSON-RPC message to the running server's `POST /mcp`.
async fn proxy(
    client: &reqwest::Client,
    origin: &str,
    token: &str,
    message: &serde_json::Value,
) -> Result<mcp::Outcome, String> {
    let response = client
        .post(format!("{origin}/mcp"))
        .bearer_auth(token)
        .json(message)
        .send()
        .await
        .map_err(|e| format!("proxy send: {e}"))?;
    if response.status() == reqwest::StatusCode::ACCEPTED {
        return Ok(mcp::Outcome::Ignored);
    }
    let value = response
        .json::<serde_json::Value>()
        .await
        .map_err(|e| format!("proxy decode: {e}"))?;
    Ok(mcp::Outcome::Response(value))
}

fn rpc_error(id: &serde_json::Value, message: impl Into<String>) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": -32603, "message": message.into()},
    })
}

fn main() {
    if let Some(code) = core_lib::document_process::maybe_run_worker() {
        std::process::exit(code);
    }
    run();
}

#[tokio::main]
async fn run() {
    let mut data_dir_arg: Option<std::path::PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => data_dir_arg = args.next().map(std::path::PathBuf::from),
            "--version" | "-V" => {
                println!("ledgermind-mcp {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--help" | "-h" => {
                println!(
                    "ledgermind-mcp — stdio MCP server for LedgerMind\n\n\
                     Newline-delimited JSON-RPC 2.0 on stdin/stdout.\n\n\
                     OPTIONS\n  --data-dir PATH   Data root shared with ledgermind-local\n\n\
                     ENV\n  LEDGERMIND_DATA_DIR   default data root"
                );
                return;
            }
            other => {
                eprintln!("unknown argument: {other} (try --help)");
                std::process::exit(2);
            }
        }
    }
    let data_dir = data_dir_arg.unwrap_or_else(local::data_dir);
    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        log(format!("cannot create data dir: {e}"));
        std::process::exit(1);
    }

    // Decide proxy vs. standalone BEFORE writing any frames — the decision is
    // per-launch, not per-request, so a mid-session server shutdown cleanly
    // fails frames rather than silently flapping between modes.
    let http = reqwest::Client::new();
    let mut proxy_token: Option<String> = None;
    let proxy_origin = running_server_origin(&http, &data_dir).await;
    let mut refused = false;
    if let Some(origin) = &proxy_origin {
        let token = match published_secret(&data_dir) {
            Some(secret) => mint_session(&http, origin, &secret).await,
            None => None,
        };
        match token {
            Some(token) => {
                proxy_token = Some(token);
                log(format!("proxying to running server at {origin}"));
            }
            None => {
                refused = true;
                log("LedgerMind is running but MCP access is off. Turn it on in the app, under Copilot on this computer.");
            }
        }
    }
    let proxy_origin = proxy_token.as_ref().map(|_| proxy_origin.unwrap());

    // Standalone mode boots the embedded runtime in-process. It is kept
    // alive for the whole stdio session and stopped on EOF.
    let mut standalone: Option<local::LocalRuntime> = None;
    if proxy_origin.is_none() && !refused {
        match local::boot(&local::LocalOptions {
            data_dir: Some(data_dir.clone()),
            ..Default::default()
        })
        .await
        {
            Ok(runtime) => {
                log(format!(
                    "standalone runtime ready (tenant {})",
                    runtime.ctx.tenant_id
                ));
                standalone = Some(runtime);
            }
            Err(e) => {
                // Fail closed per-frame: the client still reads a clean
                // JSON-RPC error instead of an immediate exit.
                log(format!("standalone boot failed: {e}"));
            }
        }
    }
    // Local mode never inherits MEDIA_STORAGE_* — the vault is the data dir.
    let media_backend = standalone
        .as_ref()
        .map(|runtime| core_lib::media::MediaBackend::Local {
            root: runtime.ctx.media_root.clone(),
        });

    let stdin = std::io::stdin();
    let mut reader = std::io::BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();

    loop {
        let frame = match mcp::read_frame(&mut reader) {
            Ok(f) => f,
            Err(e) => {
                log(format!("stdin read failed: {e}"));
                break;
            }
        };
        let Some(message) = frame else {
            break; // clean EOF
        };
        // A parse-error frame from read_frame is already a response object.
        if message.get("error").is_some() && message.get("method").is_none() {
            if mcp::write_frame(&mut writer, &message).is_err() {
                break;
            }
            continue;
        }
        let id = message
            .get("id")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let outcome =
            if let (Some(origin), Some(token)) = (proxy_origin.as_ref(), proxy_token.as_deref()) {
                match proxy(&http, origin, token, &message).await {
                    Ok(outcome) => outcome,
                    Err(e) => mcp::Outcome::Response(rpc_error(&id, e)),
                }
            } else if let Some(runtime) = &standalone {
                mcp::dispatch(
                    &runtime.registry,
                    &runtime.ctx.tenant_context(),
                    media_backend.as_ref(),
                    &message,
                )
                .await
            } else if refused {
                mcp::Outcome::Response(rpc_error(&id, "MCP access is off in LedgerMind"))
            } else {
                mcp::Outcome::Response(rpc_error(&id, "local runtime failed to boot"))
            };
        match outcome {
            mcp::Outcome::Response(value) => {
                if mcp::write_frame(&mut writer, &value).is_err() {
                    break;
                }
            }
            mcp::Outcome::Ignored => {}
        }
    }

    if let Some(runtime) = standalone {
        runtime.shutdown().await;
    }
}
