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

async fn c_books_adjustment_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "books.adjustment.post", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_books_types_adjustmentspec(c)?;
            Ok(
                crate::finance::books::service::post_adjustment(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_books_batch_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "books.batch.post", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_batchspec(c)?;
            Ok(
                crate::finance::books::service::post_batch(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_books_initialize(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "books.initialize", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_initializespec(c)?;
            Ok(
                crate::finance::books::service::initialize_book(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_books_map_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "books.map.activate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_mapactivatespec(c)?;
            Ok(crate::finance::books::service::activate_treatment_map(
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

async fn c_books_map_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "books.map.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_treatmentmapspec(c)?;
            Ok(crate::finance::books::service::create_treatment_map(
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

async fn c_books_secondary_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "books.secondary.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_secondarybookspec(c)?;
            Ok(crate::finance::books::service::create_secondary_book(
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

async fn r_books_get_map(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let map_id_v = r.q_uuid_req("map_id")?;
            let v = crate::finance::books::store::get_map(tx, map_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_books_active_map_for(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let source_kind_v = r.q_string_req("source_kind")?;
            let v =
                crate::finance::books::store::active_map_for(tx, r.ctx.entity_id(), &source_kind_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/books.adjustment.post",
            post(c_books_adjustment_post),
        )
        .route(
            "/api/v2/finance/commands/books.batch.post",
            post(c_books_batch_post),
        )
        .route(
            "/api/v2/finance/commands/books.initialize",
            post(c_books_initialize),
        )
        .route(
            "/api/v2/finance/commands/books.map.activate",
            post(c_books_map_activate),
        )
        .route(
            "/api/v2/finance/commands/books.map.create",
            post(c_books_map_create),
        )
        .route(
            "/api/v2/finance/commands/books.secondary.create",
            post(c_books_secondary_create),
        )
        .route("/api/v2/finance/reads/books/get_map", get(r_books_get_map))
        .route(
            "/api/v2/finance/reads/books/active_map_for",
            get(r_books_active_map_for),
        )
}
