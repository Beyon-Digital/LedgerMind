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

async fn c_temporal_snapshot_capture(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "temporal.snapshot.capture", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_capturespec(c)?;
            Ok(crate::finance::temporal::service::capture_snapshot(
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

async fn r_temporal_get_manifest(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let manifest_id_v = r.q_uuid_req("manifest_id")?;
            Ok(
                crate::finance::temporal::service::get_manifest(r.registry, r.ctx, manifest_id_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_temporal_list_manifests(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let report_kind_v = r.q_string("report_kind")?;
            let limit_v = r.q_i64("limit")?;
            Ok(crate::finance::temporal::service::list_manifests(
                r.registry,
                r.ctx,
                report_kind_v.as_deref(),
                limit_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_temporal_account_activity(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_activityspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            Ok(
                crate::finance::temporal::service::account_activity(r.registry, r.ctx, spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_temporal_journal_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_linesspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            Ok(crate::finance::temporal::service::journal_lines(r.registry, r.ctx, spec_v).await?)
        })
    })
    .await
}

async fn r_temporal_lineage_drilldown(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_lineagespec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            Ok(
                crate::finance::temporal::service::lineage_drilldown(r.registry, r.ctx, spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_temporal_coverage_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_coveragespec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            Ok(
                crate::finance::temporal::service::coverage_report(r.registry, r.ctx, spec_v)
                    .await?,
            )
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/temporal.snapshot.capture",
            post(c_temporal_snapshot_capture),
        )
        .route(
            "/api/v2/finance/reads/temporal/get_manifest",
            get(r_temporal_get_manifest),
        )
        .route(
            "/api/v2/finance/reads/temporal/list_manifests",
            get(r_temporal_list_manifests),
        )
        .route(
            "/api/v2/finance/reads/temporal/account_activity",
            get(r_temporal_account_activity),
        )
        .route(
            "/api/v2/finance/reads/temporal/journal_lines",
            get(r_temporal_journal_lines),
        )
        .route(
            "/api/v2/finance/reads/temporal/lineage_drilldown",
            get(r_temporal_lineage_drilldown),
        )
        .route(
            "/api/v2/finance/reads/temporal/coverage_report",
            get(r_temporal_coverage_report),
        )
}
