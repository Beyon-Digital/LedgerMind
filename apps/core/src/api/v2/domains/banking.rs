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

async fn c_banking_account_open(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "banking.account.open", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_bankaccountspec(c)?;
            Ok(crate::finance::banking::service::open_bank_account(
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

async fn c_banking_account_update(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "banking.account.update", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_bankaccountupdatespec(c)?;
            Ok(crate::finance::banking::service::update_bank_account(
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

async fn c_banking_import_commit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "banking.import.commit", |c| {
        Box::pin(async move {
            let import_id_v = c.uuid("import_id")?;
            Ok(crate::finance::banking::service::commit_import(
                c.registry,
                c.ctx,
                c.key(),
                import_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_banking_import_parse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "banking.import.parse", |c| {
        Box::pin(async move {
            let import_id_v = c.uuid("import_id")?;
            Ok(crate::finance::banking::service::parse_import(
                c.registry,
                c.ctx,
                c.key(),
                import_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_banking_import_stage(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "banking.import.stage", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_importstagespec(c)?;
            // Optional `evidence_id` names the evidence-anchored media
            // object the statement bytes live under — the wire's
            // established convention for payloads that outgrow the 64KB
            // command envelope (the media upload + evidence.register
            // chain), resolved + verified server-side by the service.
            let evidence_v = c.opt_uuid("evidence_id")?;
            Ok(crate::finance::banking::service::stage_import(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
                evidence_v,
                c.media.as_deref(),
            )
            .await?)
        })
    })
    .await
}

async fn r_banking_get_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let import_id_v = r.q_uuid_req("import_id")?;
            let v = crate::finance::banking::imports::get_import(tx, import_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/banking.account.open",
            post(c_banking_account_open),
        )
        .route(
            "/api/v2/finance/commands/banking.account.update",
            post(c_banking_account_update),
        )
        .route(
            "/api/v2/finance/commands/banking.import.commit",
            post(c_banking_import_commit),
        )
        .route(
            "/api/v2/finance/commands/banking.import.parse",
            post(c_banking_import_parse),
        )
        .route(
            "/api/v2/finance/commands/banking.import.stage",
            post(c_banking_import_stage),
        )
        .route(
            "/api/v2/finance/reads/banking/get_import",
            get(r_banking_get_import),
        )
}
