//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]
pub mod accounts;
pub mod assets;
pub mod banking;
pub mod books;
pub mod close;
pub mod commands;
pub mod commercial;
pub mod consolidation;
pub mod context;
pub mod controls;
pub mod copilot;
pub mod evidence;
pub mod expenses;
pub mod extensions;
pub mod fx;
pub mod integrations;
pub mod intercompany;
pub mod inventory;
pub mod jobs;
pub mod migration;
pub mod payables;
pub mod posting;
pub mod procurement;
pub mod projects;
pub mod receivables;
pub mod reconciliation;
pub mod reporting;
pub mod revenue;
pub mod sales;
pub mod settlements;
pub mod simulation;
pub mod temporal;
pub mod treasury;
pub mod workflow;

use crate::AppState;
use axum::Router;

pub fn router() -> Router<AppState> {
    let r = Router::new()
        .merge(accounts::router())
        .merge(assets::router())
        .merge(banking::router())
        .merge(books::router())
        .merge(close::router())
        .merge(commands::router())
        .merge(commercial::router())
        .merge(consolidation::router())
        .merge(context::router())
        .merge(controls::router())
        .merge(copilot::router())
        .merge(evidence::router())
        .merge(expenses::router())
        .merge(extensions::router())
        .merge(fx::router())
        .merge(integrations::router())
        .merge(intercompany::router())
        .merge(inventory::router())
        .merge(jobs::router())
        .merge(migration::router())
        .merge(payables::router())
        .merge(posting::router())
        .merge(procurement::router())
        .merge(projects::router())
        .merge(receivables::router())
        .merge(reconciliation::router())
        .merge(reporting::router())
        .merge(revenue::router())
        .merge(sales::router())
        .merge(settlements::router())
        .merge(simulation::router())
        .merge(temporal::router())
        .merge(treasury::router())
        .merge(workflow::router());
    r
}
