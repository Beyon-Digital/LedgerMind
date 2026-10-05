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

async fn r_reporting_ar_aging(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_agingspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v = crate::finance::reporting::sme::service::ar_aging(r.registry, r.ctx, spec_v)
                .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_ap_aging(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_agingspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v = crate::finance::reporting::sme::service::ap_aging(r.registry, r.ctx, spec_v)
                .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_customer_statement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_statementspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v = crate::finance::reporting::sme::service::customer_statement(
                r.registry, r.ctx, spec_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_vendor_statement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_statementspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v = crate::finance::reporting::sme::service::vendor_statement(
                r.registry, r.ctx, spec_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_control_tie_out(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_tieoutspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v =
                crate::finance::reporting::sme::service::control_tie_out(r.registry, r.ctx, spec_v)
                    .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_reporting_money_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let spec_v = r
                .q_spec("spec", specs::decode_moneysnapshotspec_v)?
                .ok_or_else(|| ApiErr::invalid_field("spec", "missing_required"))?;
            let v =
                crate::finance::reporting::sme::service::money_snapshot(r.registry, r.ctx, spec_v)
                    .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/reads/reporting/ar_aging",
            get(r_reporting_ar_aging),
        )
        .route(
            "/api/v2/finance/reads/reporting/ap_aging",
            get(r_reporting_ap_aging),
        )
        .route(
            "/api/v2/finance/reads/reporting/customer_statement",
            get(r_reporting_customer_statement),
        )
        .route(
            "/api/v2/finance/reads/reporting/vendor_statement",
            get(r_reporting_vendor_statement),
        )
        .route(
            "/api/v2/finance/reads/reporting/control_tie_out",
            get(r_reporting_control_tie_out),
        )
        .route(
            "/api/v2/finance/reads/reporting/money_snapshot",
            get(r_reporting_money_snapshot),
        )
}
