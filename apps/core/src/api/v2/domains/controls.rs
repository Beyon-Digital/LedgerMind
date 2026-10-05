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

async fn c_controls_alerts_acknowledge(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "controls.alerts.acknowledge", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_acknowledgespec(c)?;
            Ok(crate::finance::controls::service::acknowledge_alert(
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

async fn c_controls_definitions_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "controls.definitions.register", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_controls_types_registerspec(c)?;
            Ok(crate::finance::controls::service::register_definition(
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

async fn c_controls_evaluate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "controls.evaluate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_evaluatespec(c)?;
            Ok(
                crate::finance::controls::service::evaluate(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_controls_seed(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "controls.seed", |c| {
        Box::pin(async move {
            Ok(
                crate::finance::controls::service::seed_defaults(c.registry, c.ctx, c.key())
                    .await?,
            )
        })
    })
    .await
}

async fn r_controls_list_findings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let query_v = r
                .q_spec("query", specs::decode_findingquery_v)?
                .ok_or_else(|| ApiErr::invalid_field("query", "missing_required"))?;
            let v = crate::finance::controls::service::list_findings(r.registry, r.ctx, query_v)
                .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_controls_get_finding(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let finding_id_v = r.q_uuid_req("finding_id")?;
            Ok(
                crate::finance::controls::service::get_finding(r.registry, r.ctx, finding_id_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_controls_list_evaluations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let control_key_v = r.q_string("control_key")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::controls::service::list_evaluations(
                r.registry,
                r.ctx,
                control_key_v,
                limit_v,
            )
            .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_controls_list_definitions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let v = crate::finance::controls::service::list_definitions(r.registry, r.ctx).await?;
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
            "/api/v2/finance/commands/controls.alerts.acknowledge",
            post(c_controls_alerts_acknowledge),
        )
        .route(
            "/api/v2/finance/commands/controls.definitions.register",
            post(c_controls_definitions_register),
        )
        .route(
            "/api/v2/finance/commands/controls.evaluate",
            post(c_controls_evaluate),
        )
        .route(
            "/api/v2/finance/commands/controls.seed",
            post(c_controls_seed),
        )
        .route(
            "/api/v2/finance/reads/controls/list_findings",
            get(r_controls_list_findings),
        )
        .route(
            "/api/v2/finance/reads/controls/get_finding",
            get(r_controls_get_finding),
        )
        .route(
            "/api/v2/finance/reads/controls/list_evaluations",
            get(r_controls_list_evaluations),
        )
        .route(
            "/api/v2/finance/reads/controls/list_definitions",
            get(r_controls_list_definitions),
        )
}
