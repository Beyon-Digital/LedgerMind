//! `ledgermind-mcp` — stdio MCP server exposing the copilot tool registry.
//!
//! Configure an agentic harness (Claude Desktop, Cursor, a custom runner)
//! with this binary and it gains the same scope-checked, audited tools the
//! REST perimeter exposes — `list_accounts`, `post_journal_entry`,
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

/// Forward one JSON-RPC message to the running server's `POST /mcp`.
async fn proxy(
    client: &reqwest::Client,
    origin: &str,
    message: &serde_json::Value,
) -> Result<mcp::Outcome, String> {
    let response = client
        .post(format!("{origin}/mcp"))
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

#[tokio::main]
async fn main() {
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
    let proxy_origin = running_server_origin(&http, &data_dir).await;
    if let Some(origin) = &proxy_origin {
        log(format!("proxying to running server at {origin}"));
    }

    // Standalone mode boots the embedded runtime in-process. It is kept
    // alive for the whole stdio session and stopped on EOF.
    let mut standalone: Option<local::LocalRuntime> = None;
    if proxy_origin.is_none() {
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
    let media_backend = core_lib::media::MediaBackend::from_env().ok();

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
        let id = message.get("id").cloned().unwrap_or(serde_json::Value::Null);
        let outcome = if let Some(origin) = &proxy_origin {
            match proxy(&http, origin, &message).await {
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
