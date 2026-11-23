//! In-app notifications (AI-first surface, requirements 8.1 to 8.5).
//! Hand-written like `needs_you` and `autonomy`: `ops.rs` and `domains/*` are
//! generator output, so these routes carry their own OPS/READS lists, which
//! `meta.rs` chains into the capabilities report and `reach_coverage` into the
//! AI decision table.
//!
//! `workflow.inbox.mark_seen` goes through `wire::command` into `uow::execute`;
//! the read goes through `wire::read_tx`. The logic is `finance::workflow::inbox`.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::wire;
use crate::finance::workflow::inbox;
use crate::AppState;

pub static OPS: &[&str] = &[inbox::OP_MARK_SEEN];

pub static READS: &[(&str, &str, &str)] = &[(
    "workflow",
    "inbox_state",
    "/api/v2/finance/reads/workflow/inbox_state",
)];

/// `workflow.inbox.mark_seen` — `{seen_through}`, the `created_at` of the newest
/// Needs-you item the person had listed. The stored cursor is clamped to the
/// server's time and never moves back.
async fn mark_seen(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, inbox::OP_MARK_SEEN, |c| {
        Box::pin(async move {
            let seen_through = c.datetime("seen_through")?;
            Ok(inbox::mark_seen(c.registry, c.ctx, c.key(), seen_through).await?)
        })
    })
    .await
}

/// `reads/workflow/inbox_state` — `{seen_through, unseen_count, count, newest}`:
/// how many Needs-you items arrived since the caller last looked, and the newest
/// ten.
async fn read_inbox_state(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move { Ok(inbox::inbox_state(tx, r.registry, r.ctx).await?) })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/workflow.inbox.mark_seen",
            post(mark_seen),
        )
        .route(
            "/api/v2/finance/reads/workflow/inbox_state",
            get(read_inbox_state),
        )
}
