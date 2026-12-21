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

async fn c_document_delivery_dispatch(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "document_delivery.dispatch", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_integrations_documentdelivery_dispatchspec(c)?;
            Ok(
                crate::finance::integrations::document_delivery::service::dispatch(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_document_delivery_requeue(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "document_delivery.requeue", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_requeuespec(c)?;
            Ok(
                crate::finance::integrations::document_delivery::service::requeue(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn r_integrations_load_verified_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let header_id_v = r.q_uuid_req("header_id")?;
            let v =
                crate::finance::integrations::document_delivery::intents::load_verified_snapshot(
                    tx,
                    &r.ctx.entity_id(),
                    &header_id_v,
                )
                .await?;
            Ok(serde_json::json!([
                RowJson::into_json(v.0),
                RowJson::into_json(v.1)
            ]))
        })
    })
    .await
}

async fn r_integrations_get_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let header_id_v = r.q_uuid_req("header_id")?;
            let v = crate::finance::integrations::document_delivery::rows::get_snapshot(
                tx,
                &r.ctx.entity_id(),
                &header_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_integrations_get_artifact(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let artifact_id_v = r.q_uuid_req("artifact_id")?;
            let v = crate::finance::integrations::document_delivery::rows::get_artifact(
                tx,
                &r.ctx.entity_id(),
                &artifact_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_integrations_get_artifact_by_identity(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let render_template_v = r.q_string_req("render_template")?;
            let template_version_v = i32::try_from(r.q_i64_req("template_version")?).unwrap_or(0);
            let locale_v = r.q_string_req("locale")?;
            let content_hash_v = r.q_string_req("content_hash")?;
            let v =
                crate::finance::integrations::document_delivery::rows::get_artifact_by_identity(
                    tx,
                    &r.ctx.entity_id(),
                    &render_template_v,
                    template_version_v,
                    &locale_v,
                    &content_hash_v,
                )
                .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_integrations_get_intent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let intent_id_v = r.q_uuid_req("intent_id")?;
            let v = crate::finance::integrations::document_delivery::rows::get_intent(
                tx,
                &r.ctx.entity_id(),
                &intent_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_integrations_get_intent_by_dedupe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let dedupe_key_v = r.q_string_req("dedupe_key")?;
            let v = crate::finance::integrations::document_delivery::rows::get_intent_by_dedupe(
                tx,
                &r.ctx.entity_id(),
                &dedupe_key_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_integrations_list_attempts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let intent_id_v = r.q_uuid_req("intent_id")?;
            let v = crate::finance::integrations::document_delivery::rows::list_attempts(
                tx,
                &r.ctx.entity_id(),
                &intent_id_v,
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

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/document_delivery.dispatch",
            post(c_document_delivery_dispatch),
        )
        .route(
            "/api/v2/finance/commands/document_delivery.requeue",
            post(c_document_delivery_requeue),
        )
        .route(
            "/api/v2/finance/reads/integrations/load_verified_snapshot",
            get(r_integrations_load_verified_snapshot),
        )
        .route(
            "/api/v2/finance/reads/integrations/get_snapshot",
            get(r_integrations_get_snapshot),
        )
        .route(
            "/api/v2/finance/reads/integrations/get_artifact",
            get(r_integrations_get_artifact),
        )
        .route(
            "/api/v2/finance/reads/integrations/get_artifact_by_identity",
            get(r_integrations_get_artifact_by_identity),
        )
        .route(
            "/api/v2/finance/reads/integrations/get_intent",
            get(r_integrations_get_intent),
        )
        .route(
            "/api/v2/finance/reads/integrations/get_intent_by_dedupe",
            get(r_integrations_get_intent_by_dedupe),
        )
        .route(
            "/api/v2/finance/reads/integrations/list_attempts",
            get(r_integrations_list_attempts),
        )
}
