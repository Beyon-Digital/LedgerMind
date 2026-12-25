//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]
pub mod activity;
pub mod approval_words;
pub mod autonomy;
pub mod domains;
mod errs;
mod extraction;
pub mod inbox;
pub mod meta;
pub mod needs_you;
mod ops;
pub mod payroll;
mod public_documents;
#[cfg(test)]
mod reach_coverage;
pub mod readmodels;
pub mod rows;
pub mod specs;
pub mod suite;
pub mod tax;
#[cfg(test)]
mod tax_wire_tests;
pub mod wire;

use crate::AppState;
use axum::Router;

/// The typed `/api/v2/finance/*` surface — merge into `app_router_with`:
/// `router.merge(crate::api::v2::v2_router())` (one line; controller-owned).
pub fn v2_router() -> Router<AppState> {
    Router::new()
        .merge(domains::router())
        .merge(meta::router())
        .merge(readmodels::router())
        .merge(extraction::router())
        .merge(tax::router())
        .merge(payroll::router())
        .merge(activity::router())
        .merge(needs_you::router())
        .merge(autonomy::router())
        .merge(inbox::router())
        .merge(suite::router())
        .merge(public_documents::router())
}

#[cfg(test)]
mod no_provider_connections {
    /// The app never links a bank or payment provider with keys or sign-in.
    #[test]
    fn the_surface_has_no_provider_connector() {
        for op in super::ops::OPS.iter().chain(super::ops::INTERNAL) {
            assert!(!op.starts_with("psp."), "{op} is still listed");
        }
    }
}
