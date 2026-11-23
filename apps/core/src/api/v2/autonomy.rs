//! Autonomy and Coming up (AI-first surface, requirements 4.1 to 4.5 and 5.1 to
//! 5.6). Hand-written like `activity` and `needs_you`: `ops.rs` and `domains/*`
//! are generator output, so these routes carry their own OPS/READS lists, which
//! `meta.rs` chains into the capabilities report and `reach_coverage` into the
//! AI decision table.
//!
//! `workflow.policy.apply_preset` goes through `wire::command` into
//! `uow::execute`; the reads go through `wire::read_tx`. The logic is
//! `finance::workflow::autonomy` and `finance::reporting::coming_up`.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::wire::{self, ApiErr};
use crate::finance::reporting::coming_up;
use crate::finance::workflow::autonomy::{self, ApplyPreset};
use crate::AppState;

pub static OPS: &[&str] = &[autonomy::OP_APPLY_PRESET];

pub static READS: &[(&str, &str, &str)] = &[
    (
        "workflow",
        "autonomy",
        "/api/v2/finance/reads/workflow/autonomy",
    ),
    (
        "reporting",
        "coming_up",
        "/api/v2/finance/reads/reporting/coming_up",
    ),
];

/// `workflow.policy.apply_preset` — `{preset, cap?, currency?,
/// expected_policy_revision}`. The cap is text with at most four decimals.
async fn apply_preset(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, autonomy::OP_APPLY_PRESET, |c| {
        Box::pin(async move {
            let request = ApplyPreset {
                preset: c.string("preset")?,
                cap: c.opt_string("cap")?,
                currency: c.opt_string("currency")?,
                expected_policy_revision: c.opt_i64("expected_policy_revision")?,
            };
            Ok(autonomy::apply_preset(c.registry, c.ctx, c.key(), request).await?)
        })
    })
    .await
}

/// `reads/workflow/autonomy` — which preset is active and what it lets the AI do
/// on its own, in words.
async fn read_autonomy(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move { Ok(autonomy::autonomy(tx, r.registry, r.ctx).await?) })
    })
    .await
}

/// `reads/reporting/coming_up` — dated things ahead, as of the workspace's
/// today. `days` (1 to 90, default 14).
async fn read_coming_up(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let days = r.q_i64("days")?.unwrap_or(coming_up::DEFAULT_DAYS);
            if !(1..=coming_up::MAX_DAYS).contains(&days) {
                return Err(ApiErr::invalid_field("days", "out_of_range"));
            }
            Ok(coming_up::coming_up(tx, r.registry, r.ctx, days).await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/workflow.policy.apply_preset",
            post(apply_preset),
        )
        .route(
            "/api/v2/finance/reads/workflow/autonomy",
            get(read_autonomy),
        )
        .route(
            "/api/v2/finance/reads/reporting/coming_up",
            get(read_coming_up),
        )
}
