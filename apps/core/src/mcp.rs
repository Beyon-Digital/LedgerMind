//! Local MCP (Model Context Protocol) surface.
//!
//! A thin JSON-RPC 2.0 shell over the copilot tool registry so the user's own
//! agentic harnesses (Claude Desktop, Cursor, custom runners) can drive the
//! same scope-checked, audited tools the REST perimeter exposes:
//!
//! * `initialize` / `notifications/initialized` / `ping` — handshake.
//! * `tools/list` — mirrors [`tools::tool_specs`]; each tool's `parameters`
//!   JSON Schema is emitted verbatim as MCP `inputSchema`.
//! * `tools/call` — dispatches through [`tools::invoke`] (scope gate →
//!   TOOL_INVOKED audit → command gate), preserving the advisory-only posture.
//! * `resources/list` / `prompts/list` — empty (tools-only server).
//!
//! Two transports consume [`dispatch`]: `POST /mcp` on the running local
//! server (Streamable-HTTP style single-shot JSON responses) and the
//! `ledgermind-mcp` stdio binary (newline-delimited JSON frames).

use serde_json::{json, Value};

use crate::auth::TenantContext;
use crate::copilot::tools::{self, ToolError};
use crate::db::DbRegistry;
use crate::media::MediaBackend;

/// Highest protocol revision this server speaks.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
/// Server identification reported in `initialize`.
pub const MCP_SERVER_NAME: &str = "ledgermind";
pub const MCP_SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What `dispatch` produced for one inbound message.
#[derive(Debug)]
pub enum Outcome {
    /// A JSON-RPC response object to serialize back.
    Response(Value),
    /// A notification — no response is emitted.
    Ignored,
}

fn rpc_result(id: &Value, result: Value) -> Outcome {
    Outcome::Response(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn rpc_error(id: &Value, code: i64, message: impl Into<String>) -> Outcome {
    Outcome::Response(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {"code": code, "message": message.into()},
    }))
}

fn tool_error(err: &ToolError) -> Value {
    json!({
        "content": [{"type": "text", "text": err.to_string()}],
        "isError": true,
    })
}

fn tool_result_payload(invocation: &tools::ToolInvocation) -> Value {
    if !invocation.invoked {
        let scope = invocation.denied_scope.clone().unwrap_or_default();
        return json!({
            "content": [{"type": "text", "text":
                format!("tool denied: missing required scope {scope:?}")}],
            "isError": true,
        });
    }
    let body = invocation
        .result
        .as_ref()
        .map(|r| serde_json::to_string_pretty(r).unwrap_or_default())
        .unwrap_or_default();
    json!({
        "content": [{"type": "text", "text": body}],
        "isError": false,
    })
}

/// Dispatch one decoded JSON-RPC message against the local data plane.
///
/// `ctx` is the local tenant context the MCP session acts as — the caller's
/// own machine user with the full local scope set. Single-user local mode
/// means the MCP peer is trusted exactly like the desktop UI.
pub async fn dispatch(
    registry: &DbRegistry,
    ctx: &TenantContext,
    media_backend: Option<&MediaBackend>,
    message: &Value,
) -> Outcome {
    // Batch requests are legal JSON-RPC; MCP itself never batches, but a
    // graceful rejection beats a malformed-statement crash for probing tools.
    if message.is_array() {
        return rpc_error(&Value::Null, -32600, "batch requests are not supported");
    }
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let is_notification = message.get("id").is_none();
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    match method {
        "initialize" => {
            let negotiated = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(MCP_PROTOCOL_VERSION)
                .to_string();
            rpc_result(
                &id,
                json!({
                    "protocolVersion": negotiated,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {
                        "name": MCP_SERVER_NAME,
                        "version": MCP_SERVER_VERSION,
                    },
                }),
            )
        }
        "ping" => {
            if is_notification {
                Outcome::Ignored
            } else {
                rpc_result(&id, json!({}))
            }
        }
        "notifications/initialized" | "notifications/cancelled" | "notifications/progress" => {
            Outcome::Ignored
        }
        "tools/list" => {
            if is_notification {
                return Outcome::Ignored;
            }
            // Context-filtered set (HC06): MCP has no run mode, so the
            // session advertises the union over every mode — the same
            // registry ∩ scope ∩ canonical-capability intersection the
            // run engine and manual invoke share. A listed tool is never
            // a guaranteed denial at call time; an unlisted tool is never
            // invocable either.
            let tools: Vec<Value> = crate::copilot::capabilities::invocable_for(registry, ctx)
                .await
                .into_iter()
                .map(|spec| {
                    json!({
                        "name": spec.name,
                        "description": spec.description,
                        "inputSchema": spec.parameters,
                    })
                })
                .collect();
            rpc_result(&id, json!({"tools": tools}))
        }
        "tools/call" => {
            if is_notification {
                return Outcome::Ignored;
            }
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if name.is_empty() {
                return rpc_error(&id, -32602, "tools/call requires params.name");
            }
            match tools::invoke_with_origin(
                registry,
                ctx,
                name,
                arguments,
                media_backend,
                None,
                crate::finance::copilot::act_gate::Origin::Mcp,
            )
            .await
            {
                Ok(invocation) => rpc_result(&id, tool_result_payload(&invocation)),
                Err(err) => rpc_result(&id, tool_error(&err)),
            }
        }
        "resources/list" | "resources/templates/list" | "prompts/list" | "logging/setLevel" => {
            if is_notification {
                Outcome::Ignored
            } else {
                let result = match method {
                    "resources/list" => json!({"resources": []}),
                    "resources/templates/list" => json!({"resourceTemplates": []}),
                    "prompts/list" => json!({"prompts": []}),
                    _ => json!({}),
                };
                rpc_result(&id, result)
            }
        }
        _ if is_notification && method.starts_with("notifications/") => Outcome::Ignored,
        _ => {
            if is_notification {
                // Unknown notification → silently ignore per JSON-RPC.
                Outcome::Ignored
            } else {
                rpc_error(&id, -32601, format!("method not supported: {method}"))
            }
        }
    }
}

/// Read one newline-delimited JSON-RPC frame's line into `buf`.
/// Returns `Ok(false)` on clean EOF. Lines that are blank or unparsable are
/// skipped (returned as `None` body) rather than poisoning the stream.
pub fn read_frame(reader: &mut impl std::io::BufRead) -> std::io::Result<Option<Value>> {
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(trimmed) {
            Ok(v) => return Ok(Some(v)),
            // A single malformed frame must not kill the server (MCP peers
            // can emit logs/blank lines); surface as an error response.
            Err(e) => {
                return Ok(Some(json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {"code": -32700, "message": format!("parse error: {e}")},
                })))
            }
        }
    }
}

/// Serialize + write one JSON-RPC frame (newline-delimited).
pub fn write_frame(writer: &mut impl std::io::Write, value: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).unwrap_or_default();
    line.push('\n');
    writer.write_all(line.as_bytes())?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_frame_skips_blanks_and_parses() {
        let input = b"\n\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";
        let mut reader = std::io::BufReader::new(&input[..]);
        let frame = read_frame(&mut reader).unwrap().unwrap();
        assert_eq!(frame["method"], "ping");
        assert!(read_frame(&mut reader).unwrap().is_none());
    }

    #[test]
    fn read_frame_maps_garbage_to_parse_error() {
        let input = b"not json\n";
        let mut reader = std::io::BufReader::new(&input[..]);
        let frame = read_frame(&mut reader).unwrap().unwrap();
        assert_eq!(frame["error"]["code"], -32700);
    }
}
