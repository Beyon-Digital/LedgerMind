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

async fn r_jobs_list_open(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::jobs::dead::list_open(tx, limit_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_jobs_report_ambiguous(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let effect_id_v = r.q_uuid_req("effect_id")?;
            let lease_v = r
                .q_spec("lease", specs::decode_lease_v)?
                .ok_or_else(|| ApiErr::invalid_field("lease", "missing_required"))?;
            let evidence_v = r.q_json("evidence")?;
            let v = crate::finance::jobs::effects::report_ambiguous(
                tx,
                effect_id_v,
                &lease_v,
                evidence_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/reads/jobs/list_open",
            get(r_jobs_list_open),
        )
        .route(
            "/api/v2/finance/reads/jobs/report_ambiguous",
            get(r_jobs_report_ambiguous),
        )
}
