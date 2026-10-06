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

async fn c_revenue_billing_execute(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.billing.execute", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_executebillingspec(c)?;
            Ok(crate::finance::revenue::service::execute_billing(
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

async fn c_revenue_contract_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.contract.activate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_revenue_types_activatespec(c)?;
            Ok(crate::finance::revenue::service::activate_contract(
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

async fn c_revenue_contract_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.contract.cancel", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_revenue_types_cancelspec(c)?;
            Ok(crate::finance::revenue::service::cancel_contract(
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

async fn c_revenue_contract_complete(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.contract.complete", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_completespec(c)?;
            Ok(crate::finance::revenue::service::complete_contract(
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

async fn c_revenue_contract_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.contract.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_createcontractspec(c)?;
            Ok(crate::finance::revenue::service::create_contract(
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

async fn c_revenue_contract_modify(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.contract.modify", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_modifyspec(c)?;
            Ok(crate::finance::revenue::service::modify_contract(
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

async fn c_revenue_contract_position(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.contract.position", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_positionspec(c)?;
            Ok(crate::finance::revenue::service::contract_position(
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

async fn c_revenue_credit_issue(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.credit.issue", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_issuecreditspec(c)?;
            Ok(
                crate::finance::revenue::service::issue_credit(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_revenue_recognition_execute(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.recognition.execute", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_executerecognitionspec(c)?;
            Ok(crate::finance::revenue::service::execute_recognition(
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

async fn c_revenue_schedule_scan(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "revenue.schedule.scan", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_scanspec(c)?;
            Ok(
                crate::finance::revenue::service::scan_schedule(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_revenue_get_contract(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let contract_id_v = r.q_uuid_req("contract_id")?;
            let v = crate::finance::revenue::rows::get_contract(tx, contract_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_revenue_current_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let contract_id_v = r.q_uuid_req("contract_id")?;
            let v = crate::finance::revenue::rows::current_version(tx, contract_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_revenue_get_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let contract_version_id_v = r.q_uuid_req("contract_version_id")?;
            let v = crate::finance::revenue::rows::get_version(tx, contract_version_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/revenue.billing.execute",
            post(c_revenue_billing_execute),
        )
        .route(
            "/api/v2/finance/commands/revenue.contract.activate",
            post(c_revenue_contract_activate),
        )
        .route(
            "/api/v2/finance/commands/revenue.contract.cancel",
            post(c_revenue_contract_cancel),
        )
        .route(
            "/api/v2/finance/commands/revenue.contract.complete",
            post(c_revenue_contract_complete),
        )
        .route(
            "/api/v2/finance/commands/revenue.contract.create",
            post(c_revenue_contract_create),
        )
        .route(
            "/api/v2/finance/commands/revenue.contract.modify",
            post(c_revenue_contract_modify),
        )
        .route(
            "/api/v2/finance/commands/revenue.contract.position",
            post(c_revenue_contract_position),
        )
        .route(
            "/api/v2/finance/commands/revenue.credit.issue",
            post(c_revenue_credit_issue),
        )
        .route(
            "/api/v2/finance/commands/revenue.recognition.execute",
            post(c_revenue_recognition_execute),
        )
        .route(
            "/api/v2/finance/commands/revenue.schedule.scan",
            post(c_revenue_schedule_scan),
        )
        .route(
            "/api/v2/finance/reads/revenue/get_contract",
            get(r_revenue_get_contract),
        )
        .route(
            "/api/v2/finance/reads/revenue/current_version",
            get(r_revenue_current_version),
        )
        .route(
            "/api/v2/finance/reads/revenue/get_version",
            get(r_revenue_get_version),
        )
}
