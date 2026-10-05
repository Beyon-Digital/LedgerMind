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

async fn c_extensions_config_append(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "extensions.config.append", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_appendconfigspec(c)?;
            Ok(crate::finance::extensions::service::append_config(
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

async fn c_extensions_config_review(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "extensions.config.review", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_reviewconfigspec(c)?;
            Ok(crate::finance::extensions::service::review_config(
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

async fn c_extensions_packs_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "extensions.packs.activate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_extensions_types_activatespec(c)?;
            Ok(crate::finance::extensions::service::activate_pack(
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

async fn c_extensions_packs_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "extensions.packs.register", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_extensions_types_registerspec(c)?;
            Ok(crate::finance::extensions::service::register_pack(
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

async fn c_extensions_packs_suspend(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "extensions.packs.suspend", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_suspendspec(c)?;
            Ok(crate::finance::extensions::service::suspend_pack(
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

async fn r_extensions_list_packs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let v = crate::finance::extensions::service::list_packs(r.registry, r.ctx).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_extensions_get_pack(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let pack_id_v = r.q_string_req("pack_id")?;
            let pack_version_v = r.q_string_req("pack_version")?;
            Ok(crate::finance::extensions::service::get_pack(
                r.registry,
                r.ctx,
                &pack_id_v,
                &pack_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_extensions_list_capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let env_v: crate::finance::extensions::types::ActivationScope = r.q_enum_req("env")?;
            let v =
                crate::finance::extensions::service::list_capabilities(r.registry, r.ctx, env_v)
                    .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_extensions_list_activations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let pack_id_v = r.q_string_req("pack_id")?;
            let pack_version_v = r.q_string_req("pack_version")?;
            let v = crate::finance::extensions::service::list_activations(
                r.registry,
                r.ctx,
                &pack_id_v,
                &pack_version_v,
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
            "/api/v2/finance/commands/extensions.config.append",
            post(c_extensions_config_append),
        )
        .route(
            "/api/v2/finance/commands/extensions.config.review",
            post(c_extensions_config_review),
        )
        .route(
            "/api/v2/finance/commands/extensions.packs.activate",
            post(c_extensions_packs_activate),
        )
        .route(
            "/api/v2/finance/commands/extensions.packs.register",
            post(c_extensions_packs_register),
        )
        .route(
            "/api/v2/finance/commands/extensions.packs.suspend",
            post(c_extensions_packs_suspend),
        )
        .route(
            "/api/v2/finance/reads/extensions/list_packs",
            get(r_extensions_list_packs),
        )
        .route(
            "/api/v2/finance/reads/extensions/get_pack",
            get(r_extensions_get_pack),
        )
        .route(
            "/api/v2/finance/reads/extensions/list_capabilities",
            get(r_extensions_list_capabilities),
        )
        .route(
            "/api/v2/finance/reads/extensions/list_activations",
            get(r_extensions_list_activations),
        )
}
