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

/// `core.accounts.upsert` — the canonical chart-of-accounts write
/// (RM-02 replacement for `POST /api/v1/accounts`). Same spec contract:
/// `account_number`/`account_name`/`account_type` required, `is_active`
/// optional.
async fn c_core_accounts_upsert(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "core.accounts.upsert", |c| {
        Box::pin(async move {
            let spec_v = crate::finance::accounts::types::AccountUpsertSpec {
                account_number: c.string("account_number")?,
                account_name: c.string("account_name")?,
                account_type: c.string("account_type")?,
                is_active: c.opt_bool("is_active")?,
            };
            Ok(crate::finance::accounts::service::upsert_account(
                c.registry,
                c.ctx,
                c.key(),
                &spec_v,
            )
            .await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/v2/finance/commands/core.accounts.upsert",
        post(c_core_accounts_upsert),
    )
}
