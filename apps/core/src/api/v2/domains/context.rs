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

async fn r_context_get_book(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let id_v = r.q_uuid_req("id")?;
            let v = crate::finance::context::books::get_book(tx, id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_context_get_book_by_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let code_v = r.q_string_req("code")?;
            let v =
                crate::finance::context::books::get_book_by_code(tx, r.ctx.entity_id(), &code_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_context_active_primary_book(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let v =
                crate::finance::context::books::active_primary_book(tx, r.ctx.entity_id()).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_context_get_fiscal_period(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let id_v = r.q_uuid_req("id")?;
            let v = crate::finance::context::calendar::get_fiscal_period(tx, id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_context_get_entity_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let v =
                crate::finance::context::entity::get_entity_profile(tx, r.ctx.entity_id()).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/reads/context/get_book",
            get(r_context_get_book),
        )
        .route(
            "/api/v2/finance/reads/context/get_book_by_code",
            get(r_context_get_book_by_code),
        )
        .route(
            "/api/v2/finance/reads/context/active_primary_book",
            get(r_context_active_primary_book),
        )
        .route(
            "/api/v2/finance/reads/context/get_fiscal_period",
            get(r_context_get_fiscal_period),
        )
        .route(
            "/api/v2/finance/reads/context/get_entity_profile",
            get(r_context_get_entity_profile),
        )
}
