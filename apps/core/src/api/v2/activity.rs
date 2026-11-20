//! Done for you, undo and "Looks right" (AI-first surface, requirements 1.1 to
//! 1.8) and the AI activity log (6.1 to 6.6). Hand-written like `suite` and `tax`: `ops.rs` and `domains/*` are
//! generator output, so these routes carry their own OPS/READS lists, which
//! `meta.rs` chains into the capabilities report and `reach_coverage` into the
//! AI decision table.
//!
//! Both commands go through `wire::command` into `uow::execute`; the reads go
//! through `wire::read_tx`. The logic is `finance::copilot::activity`.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde_json::{Map, Value};

use crate::api::v2::wire::{self, ApiErr, ReadCtx};
use crate::finance::copilot::activity::{self, Cursor, Filter, Outcome, Position, Scan, CHANNELS};
use crate::AppState;

pub static OPS: &[&str] = &[activity::OP_ACKNOWLEDGE, activity::OP_UNDO];

pub static READS: &[(&str, &str, &str)] = &[
    (
        "copilot",
        "done_for_you",
        "/api/v2/finance/reads/copilot/done_for_you",
    ),
    (
        "copilot",
        "ai_activity",
        "/api/v2/finance/reads/copilot/ai_activity",
    ),
];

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

/// A `YYYY-MM-DD` query value as the start of that day, UTC.
fn day(r: &ReadCtx<'_>, field: &str) -> Result<Option<DateTime<Utc>>, ApiErr> {
    r.q_string(field)?
        .map(|raw| {
            NaiveDate::parse_from_str(&raw, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .map(|d| d.and_utc())
                .ok_or_else(|| ApiErr::invalid_field(field, "invalid_date"))
        })
        .transpose()
}

/// The activity log's filters: `outcome` (one of [`Outcome::ALL`]'s codes),
/// `channel` (one of [`CHANNELS`]), and `from` and `to` as dates, both days
/// inclusive.
fn filter(r: &ReadCtx<'_>) -> Result<Filter, ApiErr> {
    let outcome = r
        .q_string("outcome")?
        .map(|code| {
            Outcome::parse(&code).ok_or_else(|| ApiErr::invalid_field("outcome", "unknown_variant"))
        })
        .transpose()?;
    let channel = r
        .q_string("channel")?
        .map(|channel| {
            CHANNELS
                .contains(&channel.as_str())
                .then_some(channel)
                .ok_or_else(|| ApiErr::invalid_field("channel", "unknown_variant"))
        })
        .transpose()?;
    let from = day(r, "from")?;
    let to = day(r, "to")?.map(|d| d + Duration::days(1));
    if from.zip(to).is_some_and(|(from, to)| to <= from) {
        return Err(ApiErr::invalid_field("to", "before_from"));
    }
    Ok(Filter {
        outcome,
        channel,
        from,
        to,
        approval: None,
    })
}

/// `reads/copilot/ai_activity` — what the AI tried to change in this workspace,
/// newest first, for what the caller may see: governed writes, refused or
/// stopped attempts and ungated tool calls. Filters `outcome`, `channel`,
/// `from`, `to`; `limit` and `cursor` page it. Follow `next_cursor` until it is
/// absent: a rare filter can return a short page with a cursor.
async fn ai_activity(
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
                    Position::parse(&raw)
                        .ok_or_else(|| ApiErr::invalid_field("cursor", "malformed"))
                })
                .transpose()?;
            let filter = filter(r)?;
            Ok(
                activity::ai_activity(tx, r.registry, r.ctx, &filter, limit, cursor, Scan::DEFAULT)
                    .await?,
            )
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
        .route(
            "/api/v2/finance/reads/copilot/ai_activity",
            get(ai_activity),
        )
}
