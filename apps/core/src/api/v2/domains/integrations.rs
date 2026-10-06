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

async fn c_psp_connection_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "psp.connection.activate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_integrations_payments_activatespec(c)?;
            Ok(
                crate::finance::integrations::payments::service::activate_connection(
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

async fn c_psp_connection_open(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "psp.connection.open", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_openconnectionspec(c)?;
            Ok(
                crate::finance::integrations::payments::service::open_connection(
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

async fn c_psp_connection_request_activation(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "psp.connection.request_activation",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_requestactivationspec(c)?;
                Ok(
                    crate::finance::integrations::payments::service::request_activation(
                        c.registry,
                        c.ctx,
                        c.key(),
                        spec_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_psp_dispatch_attest(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "psp.dispatch.attest", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_attestspec(c)?;
            Ok(
                crate::finance::integrations::payments::service::attest_dispatch(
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

async fn c_psp_dispatch_reconcile(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "psp.dispatch.reconcile", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_reconcilespec(c)?;
            let connector_v = std::sync::Arc::new(
                crate::finance::integrations::payments::connector::ScriptedSandboxConnector::new(),
            );
            Ok(
                crate::finance::integrations::payments::service::reconcile_dispatch(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                    connector_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_psp_dispatch_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "psp.dispatch.submit", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_integrations_payments_dispatchspec(c)?;
            let connector_v = std::sync::Arc::new(
                crate::finance::integrations::payments::connector::ScriptedSandboxConnector::new(),
            );
            Ok(
                crate::finance::integrations::payments::service::submit_dispatch(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                    connector_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_psp_settlement_land(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "psp.settlement.land", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_settlementlandspec(c)?;
            Ok(
                crate::finance::integrations::payments::service::land_settlement(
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

async fn c_psp_settlement_pull(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "psp.settlement.pull", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_settlementpullspec(c)?;
            let connector_v = std::sync::Arc::new(
                crate::finance::integrations::payments::connector::ScriptedSandboxConnector::new(),
            );
            Ok(
                crate::finance::integrations::payments::service::pull_settlement(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                    connector_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_psp_webhook_receive(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "psp.webhook.receive", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_webhookspec(c)?;
            Ok(
                crate::finance::integrations::payments::service::receive_webhook(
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

async fn r_integrations_get_connection_by_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let provider_v = r.q_string_req("provider")?;
            let connection_key_v = r.q_string_req("connection_key")?;
            let v = crate::finance::integrations::payments::rows::get_connection_by_key(
                tx,
                r.ctx.entity_id(),
                &provider_v,
                &connection_key_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_integrations_get_dispatch_by_intent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let intent_id_v = r.q_uuid_req("intent_id")?;
            let v = crate::finance::integrations::payments::rows::get_dispatch_by_intent(
                tx,
                r.ctx.entity_id(),
                intent_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_integrations_get_dispatch_by_provider_ref(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let connection_id_v = r.q_uuid_req("connection_id")?;
            let provider_ref_v = r.q_string_req("provider_ref")?;
            let v = crate::finance::integrations::payments::rows::get_dispatch_by_provider_ref(
                tx,
                r.ctx.entity_id(),
                connection_id_v,
                &provider_ref_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_integrations_get_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let connection_id_v = r.q_uuid_req("connection_id")?;
            let provider_report_id_v = r.q_string_req("provider_report_id")?;
            let v = crate::finance::integrations::payments::rows::get_report(
                tx,
                r.ctx.entity_id(),
                connection_id_v,
                &provider_report_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_integrations_get_line_by_ref(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let connection_id_v = r.q_uuid_req("connection_id")?;
            let provider_ref_v = r.q_string_req("provider_ref")?;
            let v = crate::finance::integrations::payments::rows::get_line_by_ref(
                tx,
                r.ctx.entity_id(),
                connection_id_v,
                &provider_ref_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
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
            "/api/v2/finance/commands/psp.connection.activate",
            post(c_psp_connection_activate),
        )
        .route(
            "/api/v2/finance/commands/psp.connection.open",
            post(c_psp_connection_open),
        )
        .route(
            "/api/v2/finance/commands/psp.connection.request_activation",
            post(c_psp_connection_request_activation),
        )
        .route(
            "/api/v2/finance/commands/psp.dispatch.attest",
            post(c_psp_dispatch_attest),
        )
        .route(
            "/api/v2/finance/commands/psp.dispatch.reconcile",
            post(c_psp_dispatch_reconcile),
        )
        .route(
            "/api/v2/finance/commands/psp.dispatch.submit",
            post(c_psp_dispatch_submit),
        )
        .route(
            "/api/v2/finance/commands/psp.settlement.land",
            post(c_psp_settlement_land),
        )
        .route(
            "/api/v2/finance/commands/psp.settlement.pull",
            post(c_psp_settlement_pull),
        )
        .route(
            "/api/v2/finance/commands/psp.webhook.receive",
            post(c_psp_webhook_receive),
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
        .route(
            "/api/v2/finance/reads/integrations/get_connection_by_key",
            get(r_integrations_get_connection_by_key),
        )
        .route(
            "/api/v2/finance/reads/integrations/get_dispatch_by_intent",
            get(r_integrations_get_dispatch_by_intent),
        )
        .route(
            "/api/v2/finance/reads/integrations/get_dispatch_by_provider_ref",
            get(r_integrations_get_dispatch_by_provider_ref),
        )
        .route(
            "/api/v2/finance/reads/integrations/get_report",
            get(r_integrations_get_report),
        )
        .route(
            "/api/v2/finance/reads/integrations/get_line_by_ref",
            get(r_integrations_get_line_by_ref),
        )
}
