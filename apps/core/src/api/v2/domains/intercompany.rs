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

async fn c_intercompany_counterpart_accept(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "intercompany.counterpart.accept",
        |c| {
            Box::pin(async move {
                let correlation_id_v = c.string("correlation_id")?;
                let intent_digest_v = c.string("intent_digest")?;
                let approval_id_v = c.uuid("approval_id")?;
                Ok(crate::finance::intercompany::service::accept_counterpart(
                    c.registry,
                    c.ctx,
                    c.key(),
                    &correlation_id_v,
                    &intent_digest_v,
                    approval_id_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_intercompany_counterpart_reject(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "intercompany.counterpart.reject",
        |c| {
            Box::pin(async move {
                let correlation_id_v = c.string("correlation_id")?;
                let intent_digest_v = c.string("intent_digest")?;
                let approval_id_v = c.uuid("approval_id")?;
                Ok(crate::finance::intercompany::service::reject_counterpart(
                    c.registry,
                    c.ctx,
                    c.key(),
                    &correlation_id_v,
                    &intent_digest_v,
                    approval_id_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_intercompany_operation_commit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "intercompany.operation.commit", |c| {
        Box::pin(async move {
            let correlation_id_v = c.string("correlation_id")?;
            Ok(crate::finance::intercompany::service::commit_side_a(
                c.registry,
                c.ctx,
                c.key(),
                &correlation_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_intercompany_operation_compensate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "intercompany.operation.compensate",
        |c| {
            Box::pin(async move {
                let correlation_id_v = c.string("correlation_id")?;
                Ok(crate::finance::intercompany::service::compensate_operation(
                    c.registry,
                    c.ctx,
                    c.key(),
                    &correlation_id_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_intercompany_operation_compensation_required(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "intercompany.operation.compensation_required",
        |c| {
            Box::pin(async move {
                let correlation_id_v = c.string("correlation_id")?;
                let failure_code_v = c.string("failure_code")?;
                Ok(
                    crate::finance::intercompany::service::mark_compensation_required(
                        c.registry,
                        c.ctx,
                        c.key(),
                        &correlation_id_v,
                        &failure_code_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_intercompany_operation_prepare(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "intercompany.operation.prepare",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_intercompany_types_preparespec(c)?;
                Ok(crate::finance::intercompany::service::prepare_operation(
                    c.registry,
                    c.ctx,
                    c.key(),
                    &spec_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_intercompany_operation_reconcile(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "intercompany.operation.reconcile",
        |c| {
            Box::pin(async move {
                let correlation_id_v = c.string("correlation_id")?;
                Ok(crate::finance::intercompany::service::reconcile_operation(
                    c.registry,
                    c.ctx,
                    c.key(),
                    &correlation_id_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn r_intercompany_get_operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let correlation_id_v = r.q_string_req("correlation_id")?;
            let v = crate::finance::intercompany::service::get_operation(
                r.registry,
                r.ctx,
                &correlation_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_intercompany_list_operations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let v =
                crate::finance::intercompany::service::list_operations(r.registry, r.ctx).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/intercompany.counterpart.accept",
            post(c_intercompany_counterpart_accept),
        )
        .route(
            "/api/v2/finance/commands/intercompany.counterpart.reject",
            post(c_intercompany_counterpart_reject),
        )
        .route(
            "/api/v2/finance/commands/intercompany.operation.commit",
            post(c_intercompany_operation_commit),
        )
        .route(
            "/api/v2/finance/commands/intercompany.operation.compensate",
            post(c_intercompany_operation_compensate),
        )
        .route(
            "/api/v2/finance/commands/intercompany.operation.compensation_required",
            post(c_intercompany_operation_compensation_required),
        )
        .route(
            "/api/v2/finance/commands/intercompany.operation.prepare",
            post(c_intercompany_operation_prepare),
        )
        .route(
            "/api/v2/finance/commands/intercompany.operation.reconcile",
            post(c_intercompany_operation_reconcile),
        )
        .route(
            "/api/v2/finance/reads/intercompany/get_operation",
            get(r_intercompany_get_operation),
        )
        .route(
            "/api/v2/finance/reads/intercompany/list_operations",
            get(r_intercompany_list_operations),
        )
}
