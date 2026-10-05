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

async fn r_commands_list_audit_for_command(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let command_id_v = r.q_uuid_req("command_id")?;
            let v =
                crate::finance::commands::audit::list_audit_for_command(tx, command_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_commands_list_effects(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let command_id_v = r.q_uuid_req("command_id")?;
            let v = crate::finance::commands::effects::list_effects(tx, command_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_commands_read_receipt(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let operation_v = r.q_string_req("operation")?;
            let idempotency_key_v = r.q_string_req("idempotency_key")?;
            let v = crate::finance::commands::receipts::read_receipt(
                tx,
                &operation_v,
                &idempotency_key_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_commands_get_receipt(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let command_id_v = r.q_uuid_req("command_id")?;
            let v = crate::finance::commands::receipts::get_receipt(tx, command_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/reads/commands/list_audit_for_command",
            get(r_commands_list_audit_for_command),
        )
        .route(
            "/api/v2/finance/reads/commands/list_effects",
            get(r_commands_list_effects),
        )
        .route(
            "/api/v2/finance/reads/commands/read_receipt",
            get(r_commands_read_receipt),
        )
        .route(
            "/api/v2/finance/reads/commands/get_receipt",
            get(r_commands_get_receipt),
        )
}
