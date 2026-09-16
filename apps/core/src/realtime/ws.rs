//! `/ws/chat` axum wiring — accept, hold, route each text frame.
//!
//! Frame-for-frame parity with the reference endpoint: every inbound TEXT
//! frame produces exactly one reply frame; invalid JSON and validation
//! failures keep the socket open (Requirement 10.1/10.2). Hub-level
//! persistence + fan-out engage when the envelope authenticates AND carries a
//! registry-backed deployment; otherwise scaffold ack semantics apply
//! (identical wire frames either way).

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;

use crate::realtime::envelope::{handle_text_frame, ChatEnvelope};

/// Mount `/ws/chat` on the router.
pub fn route(router: axum::Router<crate::AppState>) -> axum::Router<crate::AppState> {
    router.route("/ws/chat", axum::routing::get(ws_upgrade))
}

async fn ws_upgrade(State(state): State<crate::AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| ws_session(socket, state))
}

/// One client session: sequential frame handling over a held-open socket.
async fn ws_session(mut socket: WebSocket, state: crate::AppState) {
    while let Some(Ok(msg)) = socket.recv().await {
        let raw = match msg {
            Message::Text(text) => text,
            Message::Close(_) => return,
            _ => continue, // binary/ping frames are not part of the contract
        };

        // 1. Parse + validate → reply frame (always replies; never closes).
        let reply = handle_text_frame(&raw);
        let reply_json = serde_json::to_string(&reply).unwrap_or_default();
        if socket
            .send(Message::Text(reply_json.into()))
            .await
            .is_err()
        {
            return;
        }

        // 2. Authenticated hub path: persist-before-publish. Identity comes
        //    ONLY from the token (Req 10.3); failures here are silent at the
        //    wire level beyond the already-sent frame.
        if let Ok(env) = serde_json::from_str::<ChatEnvelope>(&raw) {
            let ctx = match (state.auth_verifier.as_ref(), state.registry.as_ref()) {
                (Some(verifier), Some(registry)) => {
                    let requested_tenant = env
                        .routing
                        .get("tenant_id")
                        .and_then(|value| value.as_str());
                    crate::realtime::hub::authenticate_external_envelope(
                        verifier,
                        registry,
                        &env.authentication_token,
                        requested_tenant,
                    )
                    .await
                }
                (Some(_), None) => Err(crate::errors::HubError::Authentication(
                    "auth data plane is not configured",
                )),
                (None, _) => {
                    crate::realtime::hub::authenticate_envelope(&env.authentication_token)
                }
            };
            if let Ok(ctx) = ctx {
                if let Some(registry) = state.registry.clone() {
                    if let Ok((scope, routing_value)) =
                        crate::realtime::hub::validate_scope_routing(&env)
                    {
                        let _ = crate::realtime::hub::persist_message(
                            &registry,
                            &ctx,
                            &env,
                            ctx.user_id.clone(),
                            routing_value.clone(),
                        )
                        .await;
                        let _ = scope; // topic consumed by fan-out in later task
                    }
                }
            }
        }
    }
}
