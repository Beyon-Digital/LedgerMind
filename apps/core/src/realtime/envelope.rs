//! Realtime envelope models — the `/ws/chat` wire contract.
//!
//! Port of `finops_api.realtime.models` + the scaffold router's pure
//! validation (`ws_chat.route_chat_envelope`). Frame shapes are
//! golden-pinned by `tests-container/tests/realtime_integration.rs`.

use serde::{Deserialize, Serialize};

/// The two supported scopes.
pub const BRIDGE_SCOPE: &str = "bridge";
pub const DM_SCOPE: &str = "dm";

/// One reply frame. Serializes to exactly the reference field set/ordering
/// semantics (JSON object; clients key on fields, not order).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum ReplyFrame {
    Routed {
        status: &'static str,
        scope: String,
    },
    Error {
        status: &'static str,
        detail: String,
    },
}

pub fn routed(scope: &str) -> ReplyFrame {
    ReplyFrame::Routed {
        status: "routed",
        scope: scope.to_string(),
    }
}

pub fn error(detail: impl Into<String>) -> ReplyFrame {
    ReplyFrame::Error {
        status: "error",
        detail: detail.into(),
    }
}

/// The scope-required routing key for a valid scope, or `None`.
fn required_routing_key(scope: &str) -> Option<&'static str> {
    match scope {
        BRIDGE_SCOPE => Some("tenant_id"),
        DM_SCOPE => Some("recipient_user_id"),
        _ => None,
    }
}

/// Pure validation/routing core — total over arbitrary JSON inputs.
///
/// Returns the ack frame iff `scope` ∈ {bridge,dm} and the required routing
/// key is present and non-empty; otherwise an error frame naming the problem.
/// The socket stays open in every case (Requirement 10.2).
pub fn route_chat_envelope(envelope: &serde_json::Value) -> ReplyFrame {
    let Some(obj) = envelope.as_object() else {
        return error("invalid message envelope");
    };
    let Some(scope) = obj.get("scope").and_then(|s| s.as_str()) else {
        return error("invalid message envelope");
    };
    let Some(required_key) = required_routing_key(scope) else {
        return error("unsupported scope");
    };
    let routing = obj.get("routing").and_then(|r| r.as_object());
    let value = routing
        .and_then(|r| r.get(required_key))
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if value.is_empty() {
        return error(format!("{scope} requires {required_key}"));
    }
    routed(scope)
}

/// Parse one inbound text frame; non-JSON ⇒ error frame, socket open.
pub fn handle_text_frame(raw: &str) -> ReplyFrame {
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(v) => route_chat_envelope(&v),
        Err(_) => error("invalid message envelope"),
    }
}

/// Typed view of an authenticated bridge/dm envelope (post-validation), used
/// by the hub handlers for persistence + fan-out (Phase 7 wiring).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatEnvelope {
    #[serde(default)]
    pub action: String,
    pub scope: String,
    #[serde(rename = "authentication_token", default)]
    pub authentication_token: String,
    #[serde(default)]
    pub routing: serde_json::Value,
    #[serde(default)]
    pub payload: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    /// Golden-transcript parity against captured Python frames.
    #[test]
    fn matches_captured_transcripts() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/golden/ws/dm_ok_and_errors.json"
        );
        let transcript: Vec<serde_json::Value> =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for step in transcript {
            let sent = step["sent"].as_str().unwrap();
            let expected = &step["received"];
            let actual = handle_text_frame(sent);
            assert_eq!(
                serde_json::to_value(&actual).unwrap(),
                *expected,
                "frame drift for sent={sent}"
            );
        }
    }

    #[test]
    fn bridge_ack_and_dm_ack() {
        assert_eq!(
            handle_text_frame(r#"{"scope":"bridge","routing":{"tenant_id":"t1"}}"#),
            routed("bridge")
        );
        assert_eq!(
            handle_text_frame(r#"{"scope":"dm","routing":{"recipient_user_id":"u9"}}"#),
            routed("dm")
        );
    }

    #[test]
    fn invalid_inputs_keep_socket_open_semantics() {
        assert_eq!(
            handle_text_frame("not-json"),
            error("invalid message envelope")
        );
        assert_eq!(handle_text_frame("[1]"), error("invalid message envelope"));
        assert_eq!(handle_text_frame("{}"), error("invalid message envelope"));
    }

    // Property 18 (validation half): reply is `routed` IFF scope supported AND
    // required routing key present/non-empty; else exact reference errors.
    // Validates: Requirement 10.2
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]
        #[test]
        fn routing_gate(
            scope in "[a-z]{0,10}",
            key in "[a-z_]{0,20}",
            value in "[a-z0-9]{0,8}",
            include_routing in proptest::bool::ANY,
        ) {
            let mut env = json!({"scope": scope});
            if include_routing {
                env["routing"] = json!({ key: value });
            }
            let reply = handle_text_frame(&env.to_string());

            let supported = scope == BRIDGE_SCOPE || scope == DM_SCOPE;
            let expected = if !supported {
                error("unsupported scope")
            } else {
                let required = required_routing_key(&scope).unwrap();
                let present = include_routing
                    && !env["routing"]
                        .get(required)
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .is_empty();
                if present {
                    routed(&scope)
                } else {
                    error(format!("{scope} requires {required}"))
                }
            };
            prop_assert_eq!(
                serde_json::to_value(reply).unwrap(),
                serde_json::to_value(expected).unwrap()
            );
        }
    }
}
