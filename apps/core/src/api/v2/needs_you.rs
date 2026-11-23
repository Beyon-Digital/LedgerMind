//! Needs you and the suggestion lifecycle (AI-first surface, requirements 2.1 to
//! 2.10). Hand-written like `activity`: `ops.rs` and `domains/*` are generator
//! output, so these routes carry their own OPS/READS lists, which `meta.rs`
//! chains into the capabilities report and `reach_coverage` into the AI decision
//! table.
//!
//! `agent.suggestion.reject` goes through `wire::command` into `uow::execute`;
//! the read goes through `wire::read_tx`. The logic is
//! `finance::workflow::needs_you` and `copilot::suggestions`.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::wire::{self, ApiErr};
use crate::copilot::suggestions;
use crate::finance::workflow::needs_you::{self, Position};
use crate::AppState;

pub static OPS: &[&str] = &[suggestions::OP_REJECT];

pub static READS: &[(&str, &str, &str)] = &[(
    "workflow",
    "needs_you",
    "/api/v2/finance/reads/workflow/needs_you",
)];

/// `agent.suggestion.reject` — `{suggestion_id}`.
async fn reject_suggestion(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, suggestions::OP_REJECT, |c| {
        Box::pin(async move {
            let suggestion_id = c.uuid("suggestion_id")?;
            Ok(suggestions::reject(c.registry, c.ctx, c.key(), suggestion_id).await?)
        })
    })
    .await
}

/// `reads/workflow/needs_you` — everything that waits for the caller: the
/// approvals they may decide, work items they can act on, their own chat and
/// automatic-run proposals, and pending AI suggestions. `{items, next_cursor,
/// count}`; `limit` and `cursor` page it.
async fn needs_you(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let limit = usize::try_from(r.limit(wire::DEFAULT_PAGE_LIMIT)?)
                .unwrap_or(needs_you::DEFAULT_PAGE);
            let cursor = r
                .cursor()?
                .map(|raw| {
                    Position::parse(&raw)
                        .ok_or_else(|| ApiErr::invalid_field("cursor", "malformed"))
                })
                .transpose()?;
            Ok(needs_you::needs_you(tx, r.registry, r.ctx, limit, cursor).await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/agent.suggestion.reject",
            post(reject_suggestion),
        )
        .route("/api/v2/finance/reads/workflow/needs_you", get(needs_you))
}
