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

async fn c_assets_asset_capitalize(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.asset.capitalize", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_capitalizespec(c)?;
            Ok(crate::finance::assets::service::capitalize_asset(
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

async fn c_assets_asset_dispose(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.asset.dispose", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_disposespec(c)?;
            Ok(
                crate::finance::assets::service::dispose_asset(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_assets_asset_impair(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.asset.impair", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_impairspec(c)?;
            Ok(
                crate::finance::assets::service::impair_asset(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_assets_asset_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.asset.register", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_assetregisterspec(c)?;
            Ok(
                crate::finance::assets::service::register_asset(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_assets_deferral_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.deferral.register", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_deferralspec(c)?;
            Ok(crate::finance::assets::service::register_deferral(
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

async fn c_assets_deferral_settle(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.deferral.settle", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_settlespec(c)?;
            Ok(
                crate::finance::assets::service::settle_deferral(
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

async fn c_assets_lease_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.lease.activate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_leaseactivatespec(c)?;
            Ok(
                crate::finance::assets::service::activate_lease(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_assets_lease_profile_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.lease.profile.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_leaseprofilespec(c)?;
            Ok(crate::finance::assets::service::create_lease_profile(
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

async fn c_assets_lease_profile_enable(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.lease.profile.enable", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_leaseprofileenablespec(c)?;
            Ok(crate::finance::assets::service::enable_lease_profile(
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

async fn c_assets_lease_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.lease.register", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_leasespec(c)?;
            Ok(
                crate::finance::assets::service::register_lease(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_assets_occurrence_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.occurrence.post", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_occurrencepostspec(c)?;
            Ok(
                crate::finance::assets::service::post_occurrence(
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

async fn c_assets_occurrence_post_due(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.occurrence.post_due", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_postduespec(c)?;
            Ok(
                crate::finance::assets::service::post_due(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_assets_schedule_revise(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "assets.schedule.revise", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_revisespec(c)?;
            Ok(
                crate::finance::assets::service::revise_schedule(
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

async fn r_assets_list_schedules(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::assets::store::list_schedules(
                tx,
                r.q_string("status")?.as_deref(),
                r.cursor()?.as_deref(),
                limit_v,
            )
            .await?;
            let next = if v.len() as i64 == limit_v {
                v.last().map(|s| s.schedule_id.to_string())
            } else {
                None
            };
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                next,
            ))
        })
    })
    .await
}

async fn r_assets_list_profiles(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::assets::store::list_profiles(
                tx,
                r.q_string("status")?.as_deref(),
                r.cursor()?.as_deref(),
                limit_v,
            )
            .await?;
            let next = if v.len() as i64 == limit_v {
                v.last().map(|p| p.profile_id.to_string())
            } else {
                None
            };
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                next,
            ))
        })
    })
    .await
}

async fn r_assets_get_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let schedule_version_id_v = r.q_uuid_req("schedule_version_id")?;
            let v = crate::finance::assets::store::get_version(tx, schedule_version_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_assets_current_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let schedule_id_v = r.q_uuid_req("schedule_id")?;
            let v = crate::finance::assets::store::current_version(tx, schedule_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_assets_get_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let profile_id_v = r.q_uuid_req("profile_id")?;
            let v = crate::finance::assets::store::get_profile(tx, profile_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/assets.asset.capitalize",
            post(c_assets_asset_capitalize),
        )
        .route(
            "/api/v2/finance/commands/assets.asset.dispose",
            post(c_assets_asset_dispose),
        )
        .route(
            "/api/v2/finance/commands/assets.asset.impair",
            post(c_assets_asset_impair),
        )
        .route(
            "/api/v2/finance/commands/assets.asset.register",
            post(c_assets_asset_register),
        )
        .route(
            "/api/v2/finance/commands/assets.deferral.register",
            post(c_assets_deferral_register),
        )
        .route(
            "/api/v2/finance/commands/assets.deferral.settle",
            post(c_assets_deferral_settle),
        )
        .route(
            "/api/v2/finance/commands/assets.lease.activate",
            post(c_assets_lease_activate),
        )
        .route(
            "/api/v2/finance/commands/assets.lease.profile.create",
            post(c_assets_lease_profile_create),
        )
        .route(
            "/api/v2/finance/commands/assets.lease.profile.enable",
            post(c_assets_lease_profile_enable),
        )
        .route(
            "/api/v2/finance/commands/assets.lease.register",
            post(c_assets_lease_register),
        )
        .route(
            "/api/v2/finance/commands/assets.occurrence.post",
            post(c_assets_occurrence_post),
        )
        .route(
            "/api/v2/finance/commands/assets.occurrence.post_due",
            post(c_assets_occurrence_post_due),
        )
        .route(
            "/api/v2/finance/commands/assets.schedule.revise",
            post(c_assets_schedule_revise),
        )
        .route(
            "/api/v2/finance/reads/assets/list_schedules",
            get(r_assets_list_schedules),
        )
        .route(
            "/api/v2/finance/reads/assets/list_profiles",
            get(r_assets_list_profiles),
        )
        .route(
            "/api/v2/finance/reads/assets/get_version",
            get(r_assets_get_version),
        )
        .route(
            "/api/v2/finance/reads/assets/current_version",
            get(r_assets_current_version),
        )
        .route(
            "/api/v2/finance/reads/assets/get_profile",
            get(r_assets_get_profile),
        )
}
