//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]
pub mod wire;
pub mod specs;
pub mod rows;
mod errs;
mod ops;
pub mod meta;
pub mod readmodels;
pub mod domains;

use axum::Router;
use crate::AppState;

/// The typed `/api/v2/finance/*` surface — merge into `app_router_with`:
/// `router.merge(crate::api::v2::v2_router())` (one line; controller-owned).
pub fn v2_router() -> Router<AppState> {
    Router::new()
        .merge(domains::router())
        .merge(meta::router())
        .merge(readmodels::router())
}
