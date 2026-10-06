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

async fn c_expenses_card_clear(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.card.clear", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_cardclearspec(c)?;
            Ok(
                crate::finance::expenses::service::clear_card(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_expenses_claim_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.claim.cancel", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_expenses_types_cancelspec(c)?;
            Ok(
                crate::finance::expenses::service::cancel_claim(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_expenses_claim_decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.claim.decide", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_expenses_types_decidespec(c)?;
            Ok(
                crate::finance::expenses::service::decide_claim(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_expenses_claim_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.claim.post", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_expenses_types_postspec(c)?;
            Ok(
                crate::finance::expenses::service::post_claim(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_expenses_claim_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.claim.register", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_expenses_types_registerspec(c)?;
            Ok(crate::finance::expenses::service::register_claim(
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

async fn c_expenses_claim_resolve_duplicate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "expenses.claim.resolve_duplicate",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_expenses_types_resolveduplicatespec(c)?;
                Ok(crate::finance::expenses::service::resolve_duplicate_claim(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_expenses_claim_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.claim.submit", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_expenses_types_submitspec(c)?;
            Ok(
                crate::finance::expenses::service::submit_claim(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_expenses_claim_sync(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.claim.sync", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_syncspec(c)?;
            Ok(
                crate::finance::expenses::service::sync_claim(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_expenses_claim_void(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.claim.void", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_expenses_types_voidspec(c)?;
            Ok(
                crate::finance::expenses::service::void_claim(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_expenses_policy_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.policy.activate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_policyactivatespec(c)?;
            Ok(crate::finance::expenses::service::activate_policy(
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

async fn c_expenses_policy_upsert(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "expenses.policy.upsert", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_policyupsertspec(c)?;
            Ok(
                crate::finance::expenses::service::upsert_policy(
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

async fn r_expenses_get_claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let claim_id_v = r.q_uuid_req("claim_id")?;
            let v = crate::finance::expenses::rows::get_claim(tx, &r.ctx.entity_id(), &claim_id_v)
                .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_expenses_list_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let claim_id_v = r.q_uuid_req("claim_id")?;
            let v = crate::finance::expenses::rows::list_lines(tx, &claim_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_expenses_list_receipts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let claim_id_v = r.q_uuid_req("claim_id")?;
            let v = crate::finance::expenses::rows::list_receipts(tx, &claim_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_expenses_get_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let profile_id_v = r.q_uuid_req("profile_id")?;
            let v =
                crate::finance::expenses::rows::get_profile(tx, &r.ctx.entity_id(), &profile_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_expenses_active_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let v = crate::finance::expenses::rows::active_profile(tx, &r.ctx.entity_id()).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_expenses_list_rates(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let profile_id_v = r.q_uuid_req("profile_id")?;
            let v = crate::finance::expenses::rows::list_rates(tx, &profile_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_expenses_get_clearing(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let clearing_id_v = r.q_uuid_req("clearing_id")?;
            let v = crate::finance::expenses::rows::get_clearing(
                tx,
                &r.ctx.entity_id(),
                &clearing_id_v,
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
            "/api/v2/finance/commands/expenses.card.clear",
            post(c_expenses_card_clear),
        )
        .route(
            "/api/v2/finance/commands/expenses.claim.cancel",
            post(c_expenses_claim_cancel),
        )
        .route(
            "/api/v2/finance/commands/expenses.claim.decide",
            post(c_expenses_claim_decide),
        )
        .route(
            "/api/v2/finance/commands/expenses.claim.post",
            post(c_expenses_claim_post),
        )
        .route(
            "/api/v2/finance/commands/expenses.claim.register",
            post(c_expenses_claim_register),
        )
        .route(
            "/api/v2/finance/commands/expenses.claim.resolve_duplicate",
            post(c_expenses_claim_resolve_duplicate),
        )
        .route(
            "/api/v2/finance/commands/expenses.claim.submit",
            post(c_expenses_claim_submit),
        )
        .route(
            "/api/v2/finance/commands/expenses.claim.sync",
            post(c_expenses_claim_sync),
        )
        .route(
            "/api/v2/finance/commands/expenses.claim.void",
            post(c_expenses_claim_void),
        )
        .route(
            "/api/v2/finance/commands/expenses.policy.activate",
            post(c_expenses_policy_activate),
        )
        .route(
            "/api/v2/finance/commands/expenses.policy.upsert",
            post(c_expenses_policy_upsert),
        )
        .route(
            "/api/v2/finance/reads/expenses/get_claim",
            get(r_expenses_get_claim),
        )
        .route(
            "/api/v2/finance/reads/expenses/list_lines",
            get(r_expenses_list_lines),
        )
        .route(
            "/api/v2/finance/reads/expenses/list_receipts",
            get(r_expenses_list_receipts),
        )
        .route(
            "/api/v2/finance/reads/expenses/get_profile",
            get(r_expenses_get_profile),
        )
        .route(
            "/api/v2/finance/reads/expenses/active_profile",
            get(r_expenses_active_profile),
        )
        .route(
            "/api/v2/finance/reads/expenses/list_rates",
            get(r_expenses_list_rates),
        )
        .route(
            "/api/v2/finance/reads/expenses/get_clearing",
            get(r_expenses_get_clearing),
        )
}
