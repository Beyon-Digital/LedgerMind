//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::rows::RowJson;
use crate::api::v2::wire::ApiErr;
use crate::api::v2::{specs, wire};
use crate::AppState;

async fn c_recon_adjustment_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.adjustment.record", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_reconciliation_service_adjustmentspec(c)?;
            Ok(
                crate::finance::reconciliation::service::api::record_adjustment(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_recon_candidates_generate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.candidates.generate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_generatespec(c)?;
            Ok(
                crate::finance::reconciliation::service::api::generate_candidates_command(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_recon_line_ignore(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.line.ignore", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_ignorespec(c)?;
            Ok(crate::finance::reconciliation::service::api::ignore_line(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_recon_line_park(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.line.park", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_parkspec(c)?;
            Ok(crate::finance::reconciliation::service::api::park_line(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_recon_match_commit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.match.commit", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_commitspec(c)?;
            Ok(crate::finance::reconciliation::service::api::commit_match(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_recon_match_confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.match.confirm", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_confirmspec(c)?;
            Ok(crate::finance::reconciliation::service::api::confirm_match(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_recon_match_reject(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.match.reject", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_rejectspec(c)?;
            Ok(crate::finance::reconciliation::service::api::reject_match(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_recon_match_reverse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.match.reverse", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_reconciliation_service_reversespec(c)?;
            Ok(crate::finance::reconciliation::service::api::reverse_match(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_recon_session_close(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.session.close", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_reconciliation_service_closespec(c)?;
            Ok(crate::finance::reconciliation::service::api::close_session(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_recon_session_open(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "recon.session.open", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_opensessionspec(c)?;
            Ok(crate::finance::reconciliation::service::api::open_session(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_reconciliation_fetch_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let session_id_v = r.q_uuid_req("session_id")?;
            let v = crate::finance::reconciliation::service::rows::fetch_session(tx, session_id_v)
                .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_reconciliation_fetch_session_line(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let session_id_v = r.q_uuid_req("session_id")?;
            let bank_line_id_v = r.q_uuid_req("bank_line_id")?;
            let v = crate::finance::reconciliation::service::rows::fetch_session_line(
                tx,
                session_id_v,
                bank_line_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_reconciliation_fetch_session_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let session_id_v = r.q_uuid_req("session_id")?;
            let v = crate::finance::reconciliation::service::rows::fetch_session_lines(
                tx,
                session_id_v,
            )
            .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_reconciliation_fetch_bank_line(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let bank_line_id_v = r.q_uuid_req("bank_line_id")?;
            let for_update_v = r.q_bool_req("for_update")?;
            let v = crate::finance::reconciliation::service::rows::fetch_bank_line(
                tx,
                r.ctx.entity_id(),
                bank_line_id_v,
                for_update_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_reconciliation_fetch_match(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let match_id_v = r.q_uuid_req("match_id")?;
            let v =
                crate::finance::reconciliation::service::rows::fetch_match(tx, match_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_reconciliation_match_left_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let match_id_v = r.q_uuid_req("match_id")?;
            let v = crate::finance::reconciliation::service::rows::match_left_lines(tx, match_id_v)
                .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_reconciliation_fetch_adjustment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let adjustment_id_v = r.q_uuid_req("adjustment_id")?;
            let v = crate::finance::reconciliation::service::rows::fetch_adjustment(
                tx,
                adjustment_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_reconciliation_fetch_adjustment_by_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let bank_line_id_v = r.q_uuid_req("bank_line_id")?;
            let classification_v = r.q_string_req("classification")?;
            let v = crate::finance::reconciliation::service::rows::fetch_adjustment_by_key(
                tx,
                r.ctx.entity_id(),
                bank_line_id_v,
                &classification_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_reconciliation_match_events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let match_id_v = r.q_uuid_req("match_id")?;
            let v =
                crate::finance::reconciliation::service::rows::match_events(tx, match_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

/// `GET .../reconciliation/session_matches` — the session's matches in
/// the open lifecycle states (PROPOSED + CONFIRMED: proposals awaiting a
/// decision and decisions not yet committed). `state=` narrows to an
/// explicit comma list of state codes; `state=all` lists every state.
/// Keyset-paged on `match_id` (the deterministic session+candidate
/// digest), so `match.commit`/`match.confirm`/`match.reject` accept the
/// listed ids verbatim — no client-side digest needed.
async fn r_reconciliation_session_matches(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let session_id_v = r.q_uuid_req("session_id")?;
            let states: Vec<&'static str> = match r.q_string("state")? {
                Some(raw) if raw == "all" => Vec::new(),
                Some(raw) => raw
                    .split(',')
                    .map(|s| {
                        let s = s.trim();
                        crate::finance::reconciliation::service::types::MatchState::parse(s)
                            .map(|st| st.as_str())
                            .ok_or_else(|| ApiErr::invalid_field("state", "unknown_state"))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                None => vec!["PROPOSED", "CONFIRMED"],
            };
            let limit = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let after = r
                .cursor()?
                .map(|c| {
                    uuid::Uuid::parse_str(&c)
                        .map_err(|_| ApiErr::invalid_field("cursor", "malformed_cursor"))
                })
                .transpose()?;
            let v = crate::finance::reconciliation::service::rows::session_matches_page(
                tx,
                session_id_v,
                &states,
                after,
                limit,
            )
            .await?;
            let next_cursor = if v.len() as i64 >= limit {
                v.last().map(|m| m.match_id.to_string())
            } else {
                None
            };
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                next_cursor,
            ))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/recon.adjustment.record",
            post(c_recon_adjustment_record),
        )
        .route(
            "/api/v2/finance/commands/recon.candidates.generate",
            post(c_recon_candidates_generate),
        )
        .route(
            "/api/v2/finance/commands/recon.line.ignore",
            post(c_recon_line_ignore),
        )
        .route(
            "/api/v2/finance/commands/recon.line.park",
            post(c_recon_line_park),
        )
        .route(
            "/api/v2/finance/commands/recon.match.commit",
            post(c_recon_match_commit),
        )
        .route(
            "/api/v2/finance/commands/recon.match.confirm",
            post(c_recon_match_confirm),
        )
        .route(
            "/api/v2/finance/commands/recon.match.reject",
            post(c_recon_match_reject),
        )
        .route(
            "/api/v2/finance/commands/recon.match.reverse",
            post(c_recon_match_reverse),
        )
        .route(
            "/api/v2/finance/commands/recon.session.close",
            post(c_recon_session_close),
        )
        .route(
            "/api/v2/finance/commands/recon.session.open",
            post(c_recon_session_open),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/fetch_session",
            get(r_reconciliation_fetch_session),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/fetch_session_line",
            get(r_reconciliation_fetch_session_line),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/fetch_session_lines",
            get(r_reconciliation_fetch_session_lines),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/fetch_bank_line",
            get(r_reconciliation_fetch_bank_line),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/fetch_match",
            get(r_reconciliation_fetch_match),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/match_left_lines",
            get(r_reconciliation_match_left_lines),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/fetch_adjustment",
            get(r_reconciliation_fetch_adjustment),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/fetch_adjustment_by_key",
            get(r_reconciliation_fetch_adjustment_by_key),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/match_events",
            get(r_reconciliation_match_events),
        )
        .route(
            "/api/v2/finance/reads/reconciliation/session_matches",
            get(r_reconciliation_session_matches),
        )
}
