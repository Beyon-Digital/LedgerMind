//! The `/ws/chat` WebSocket upgrade.
//!
//! # What is implemented, and what is not
//!
//! **Implemented:** the upgrade itself. Requirement 1.1 obliges the unified
//! backend to serve `GET /health`, `POST /graphql`, and the `/ws/chat` WebSocket
//! upgrade *from a single Axum router in a single process*, and that obligation
//! is discharged here and in [`crate::app::build_router`]: a conforming
//! handshake on `/ws/chat` is answered with `101 Switching Protocols` by the
//! same router that answers the other two paths.
//!
//! **Not implemented:** anything a frame means. The frozen envelope contract —
//! the `{"status":"routed","scope":…}` ack and the three exact error strings
//! `invalid message envelope`, `unsupported scope`, and `{scope} requires {key}`
//! (Requirements 2.8–2.11) — is `route_chat_envelope`'s, and that function is
//! task 5.1. The hub's authenticate → validate → dispatch chain is task 5.8.
//!
//! So the socket opens and is then closed immediately with an explicit reason.
//! That behaviour is **scaffolding, and it is deliberately not the frozen
//! contract**: a client sending a well-formed envelope today receives no ack and
//! the socket does not stay open. Both of those are contract violations, which
//! is exactly why the close carries a reason naming the gap rather than
//! pretending to route. The alternative — echoing an ack — would be worse: it
//! would satisfy a smoke test while the routing, persistence, and fan-out
//! obligations that give the ack its meaning were still absent.

use std::sync::Arc;

use axum::{
    extract::{
        State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};

use crate::{app::AppState, realtime::hub::RealtimeHub};

/// WebSocket close code sent while realtime dispatch is unavailable.
///
/// 1011 is "the server encountered an unexpected condition that prevented it
/// from fulfilling the request" (RFC 6455 §7.4.1). A missing subsystem is
/// server-side and not the client's to correct, so 1011 is accurate — and it is
/// distinguishable from a normal 1000 close, so a client cannot mistake this for
/// an orderly end of session.
pub const SCAFFOLD_CLOSE_CODE: u16 = 1011;

/// Reason accompanying [`SCAFFOLD_CLOSE_CODE`].
///
/// **Not part of the frozen contract.** It exists so an operator or a `apps/web`
/// developer who connects during phase 3 is told why, instead of watching a
/// socket drop silently. It is removed when task 5.8 installs dispatch.
pub const SCAFFOLD_CLOSE_REASON: &str = "realtime dispatch not installed (spec phase 4)";

/// Handles `GET /ws/chat`: completes the WebSocket handshake, then serves the
/// socket.
///
/// Authentication is deliberately absent from this signature. `/ws/chat`
/// authenticates **per envelope**, from the envelope's own
/// `authentication_token` member, never from a request header — so there is no
/// bearer token to resolve at upgrade time and the upgrade itself is not an
/// authentication bypass in the sense `/health` is. The per-envelope gate lands
/// with the hub (task 5.8).
pub async fn ws_chat(upgrade: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    let hub = Arc::clone(&state.hub);
    upgrade.on_upgrade(move |socket| serve_socket(hub, socket))
}

/// Serves one upgraded socket.
///
/// Takes the hub even though it does not consult it yet: the parameter is the
/// seam task 5.8 dispatches through, and threading it now means the handler's
/// shape does not change when the hub gains behaviour.
async fn serve_socket(hub: Arc<RealtimeHub>, mut socket: WebSocket) {
    // Silences the unused-binding warning without dropping the seam. Task 5.8
    // replaces this with the register / read-loop / unregister lifecycle.
    let _hub = hub;

    // A failed send means the peer already went away, which is not an error
    // worth reporting: there is no session state to unwind.
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code: SCAFFOLD_CLOSE_CODE,
            reason: SCAFFOLD_CLOSE_REASON.into(),
        })))
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scaffold_close_is_distinguishable_from_an_orderly_close() {
        // 1000 is a normal closure. Reporting the absent subsystem as 1000 would
        // let a client treat a missing feature as a completed session.
        assert_ne!(SCAFFOLD_CLOSE_CODE, 1000);
        assert_eq!(SCAFFOLD_CLOSE_CODE, 1011);
    }

    #[test]
    fn the_close_reason_names_the_gap_rather_than_the_client() {
        assert!(SCAFFOLD_CLOSE_REASON.contains("not installed"));
        // RFC 6455 caps a close reason at 123 bytes.
        assert!(
            SCAFFOLD_CLOSE_REASON.len() <= 123,
            "close reason is {} bytes",
            SCAFFOLD_CLOSE_REASON.len()
        );
    }

    /// The frozen frame strings belong to `route_chat_envelope` (task 5.1). If
    /// one of them appeared here it would mean the scaffold had started
    /// answering the frozen contract from the wrong place.
    #[test]
    fn the_scaffold_claims_none_of_the_frozen_frame_strings() {
        for frozen in [
            "invalid message envelope",
            "unsupported scope",
            "\"status\":\"routed\"",
        ] {
            assert!(
                !SCAFFOLD_CLOSE_REASON.contains(frozen),
                "the scaffold must not emit the frozen frame string {frozen}"
            );
        }
    }
}
