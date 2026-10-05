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
use crate::finance::migration::service;
use crate::AppState;

/// `migration.activate` — promote an operation to ACTIVE after the
/// bound approval lands (POLICIES: `approval_bound`).
async fn c_migration_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.activate", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            let approval_id_v = c.uuid("approval_id")?;
            Ok(
                service::activate_operation(c.registry, c.ctx, &operation_id_v, &approval_id_v)
                    .await?,
            )
        })
    })
    .await
}

/// `migration.approve` — bind an approval decision to an operation.
async fn c_migration_approve(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.approve", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            let approval_id_v = c.uuid("approval_id")?;
            Ok(
                service::approve_operation(c.registry, c.ctx, &operation_id_v, &approval_id_v)
                    .await?,
            )
        })
    })
    .await
}

/// `migration.backup` — run the pre-flight backup stage.
async fn c_migration_backup(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.backup", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(
                service::backup_operation(c.registry, &c.registry.catalog, c.ctx, &operation_id_v)
                    .await?,
            )
        })
    })
    .await
}

/// `migration.expand` — book a claim alongside the bound approval.
async fn c_migration_expand(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.expand", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(
                service::expand_operation(c.registry, &c.registry.catalog, c.ctx, &operation_id_v)
                    .await?,
            )
        })
    })
    .await
}

/// `migration.external_scan` — run the external-system scan stage.
async fn c_migration_external_scan(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.external_scan", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(service::external_scan_operation(c.registry, c.ctx, &operation_id_v).await?)
        })
    })
    .await
}

/// `migration.open` — create a new migration operation (operator-only).
async fn c_migration_open(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.open", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_newmigrationoperation(c)?;
            Ok(service::open_operation(c.registry, c.ctx, &spec_v).await?)
        })
    })
    .await
}

/// `migration.postcheck` — run the post-migration verification stage.
async fn c_migration_postcheck(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.postcheck", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(service::postcheck_operation(c.registry, c.ctx, &operation_id_v).await?)
        })
    })
    .await
}

/// `migration.preflight` — run the pre-flight checks; `accept_review`
/// (optional, default false) auto-accepts a review-verdict plan.
async fn c_migration_preflight(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.preflight", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            let accept_review_v = c.opt_bool("accept_review")?.unwrap_or(false);
            Ok(service::preflight_operation(
                c.registry,
                &c.registry.catalog,
                c.ctx,
                &operation_id_v,
                accept_review_v,
            )
            .await?)
        })
    })
    .await
}

/// `migration.quiesce` — quiesce legacy writers ahead of cutover.
async fn c_migration_quiesce(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.quiesce", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(service::quiesce_operation(c.registry, c.ctx, &operation_id_v).await?)
        })
    })
    .await
}

/// `migration.rehearse_restore` — rehearse restoring from the backup
/// (optional `set_id` selects a non-latest backup set).
async fn c_migration_rehearse_restore(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.rehearse_restore", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            let set_id_v = c.opt_uuid("set_id")?;
            Ok(
                service::rehearse_operation(c.registry, c.ctx, &operation_id_v, set_id_v.as_ref())
                    .await?,
            )
        })
    })
    .await
}

/// `migration.resume` — resume a suspended operation.
async fn c_migration_resume(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.resume", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(service::resume_operation(c.registry, c.ctx, &operation_id_v).await?)
        })
    })
    .await
}

/// `migration.rollback` — roll back to the recorded checkpoint.
async fn c_migration_rollback(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.rollback", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(service::rollback_operation(c.registry, c.ctx, &operation_id_v).await?)
        })
    })
    .await
}

/// `migration.status` — operator-facing status probe; read-shaped but
/// mounted as a command (uow/Execution envelope — the existing
/// migration-op convention, member-inspectable per POLICIES).
async fn c_migration_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.status", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(service::status_operation(c.registry, c.ctx, &operation_id_v).await?)
        })
    })
    .await
}

/// `migration.verify` — run the verification stage.
async fn c_migration_verify(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "migration.verify", |c| {
        Box::pin(async move {
            let operation_id_v = c.uuid("operation_id")?;
            Ok(service::verify_operation(c.registry, c.ctx, &operation_id_v).await?)
        })
    })
    .await
}

/// `migration.list_operations` — member-visible operation list
/// (`entity_id` optional filter). Pure read — mounted via `wire::read`
/// (the fn returns `Vec<Value>`, not an Execution envelope).
async fn r_migration_list_operations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let entity_id_v = r.q_uuid("entity_id")?;
            let ops = service::list_operations(r.registry, r.ctx, entity_id_v).await?;
            Ok(ops)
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
            "/api/v2/finance/commands/migration.approve",
            post(c_migration_approve),
        )
        .route(
            "/api/v2/finance/commands/migration.backup",
            post(c_migration_backup),
        )
        .route(
            "/api/v2/finance/commands/migration.expand",
            post(c_migration_expand),
        )
        .route(
            "/api/v2/finance/commands/migration.external_scan",
            post(c_migration_external_scan),
        )
        .route(
            "/api/v2/finance/commands/migration.open",
            post(c_migration_open),
        )
        .route(
            "/api/v2/finance/commands/migration.postcheck",
            post(c_migration_postcheck),
        )
        .route(
            "/api/v2/finance/commands/migration.preflight",
            post(c_migration_preflight),
        )
        .route(
            "/api/v2/finance/commands/migration.quiesce",
            post(c_migration_quiesce),
        )
        .route(
            "/api/v2/finance/commands/migration.rehearse_restore",
            post(c_migration_rehearse_restore),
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
            "/api/v2/finance/commands/migration.status",
            post(c_migration_status),
        )
        .route(
            "/api/v2/finance/commands/migration.verify",
            post(c_migration_verify),
        )
        .route(
            "/api/v2/finance/reads/migration/list_operations",
            get(r_migration_list_operations),
        )
}
