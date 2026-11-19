//! Done for you, undo and "Looks right" (AI-first surface, requirements 1.1 to
//! 1.8). Hand-written like `suite` and `tax`: `ops.rs` and `domains/*` are
//! generator output, so these routes carry their own OPS/READS lists, which
//! `meta.rs` chains into the capabilities report and `reach_coverage` into the
//! AI decision table.
//!
//! Both commands go through `wire::command` into `uow::execute`; the read goes
//! through `wire::read_tx`. The logic is `finance::copilot::activity`.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::wire::{self, ApiErr};
use crate::finance::copilot::activity::{self, Cursor};
use crate::AppState;

pub static OPS: &[&str] = &[activity::OP_ACKNOWLEDGE, activity::OP_UNDO];

pub static READS: &[(&str, &str, &str)] = &[(
    "copilot",
    "done_for_you",
    "/api/v2/finance/reads/copilot/done_for_you",
)];

/// `agent.activity.undo` — `{approval_id, accounting_date?}`. The date is for a
/// journal only; the key is the request's.
async fn undo(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, activity::OP_UNDO, |c| {
        Box::pin(async move {
            let approval_id = c.uuid("approval_id")?;
            let accounting_date = c.opt_date("accounting_date")?;
            Ok(activity::undo(c.registry, c.ctx, c.key(), approval_id, accounting_date).await?)
        })
    })
    .await
}

/// `agent.activity.acknowledge` — `{approval_id}`.
async fn acknowledge(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, activity::OP_ACKNOWLEDGE, |c| {
        Box::pin(async move {
            let approval_id = c.uuid("approval_id")?;
            Ok(activity::acknowledge(c.registry, c.ctx, c.key(), approval_id).await?)
        })
    })
    .await
}

/// `reads/copilot/done_for_you` — the last 30 days of AI writes the workspace
/// policy let through on their own, newest first, for what the caller may see.
async fn done_for_you(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let limit = usize::try_from(r.limit(wire::DEFAULT_PAGE_LIMIT)?)
                .unwrap_or(activity::DEFAULT_PAGE);
            let cursor = r
                .cursor()?
                .map(|raw| {
                    Cursor::parse(&raw).ok_or_else(|| ApiErr::invalid_field("cursor", "malformed"))
                })
                .transpose()?;
            Ok(activity::done_for_you(tx, r.registry, r.ctx, limit, cursor).await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/finance/commands/agent.activity.undo", post(undo))
        .route(
            "/api/v2/finance/commands/agent.activity.acknowledge",
            post(acknowledge),
        )
        .route(
            "/api/v2/finance/reads/copilot/done_for_you",
            get(done_for_you),
        )
}
