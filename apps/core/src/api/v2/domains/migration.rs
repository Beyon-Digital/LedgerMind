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

async fn c_migration_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.activate", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            let approval_id_v = c.uuid("approval_id")?;
            Ok(crate::finance::migration::service::activate_operation(
                c.registry,
                c.ctx,
                &operation_id_v,
                &approval_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_migration_expand(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.expand", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(crate::finance::migration::service::expand_operation(
                c.registry,
                &c.registry.catalog,
                c.ctx,
                &operation_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_migration_open(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.open", |c| {
        Box::pin(async move {
            let input_v = specs::decode_newmigrationoperation(c)?;
            Ok(
                crate::finance::migration::service::open_operation(c.registry, c.ctx, &input_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_migration_resume(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.resume", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(crate::finance::migration::service::resume_operation(
                c.registry,
                c.ctx,
                &operation_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_migration_rollback(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.rollback", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(crate::finance::migration::service::rollback_operation(
                c.registry,
                c.ctx,
                &operation_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_migration_verify(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.verify", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(crate::finance::migration::service::verify_operation(
                c.registry,
                c.ctx,
                &operation_id_v,
            )
            .await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/migration.activate",
            post(c_migration_activate),
        )
        .route(
            "/api/v2/finance/commands/migration.expand",
            post(c_migration_expand),
        )
        .route(
            "/api/v2/finance/commands/migration.open",
            post(c_migration_open),
        )
        .route(
            "/api/v2/finance/commands/migration.resume",
            post(c_migration_resume),
        )
        .route(
            "/api/v2/finance/commands/migration.rollback",
            post(c_migration_rollback),
        )
        .route(
            "/api/v2/finance/commands/migration.verify",
            post(c_migration_verify),
        )
}
