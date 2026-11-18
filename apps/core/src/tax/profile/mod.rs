//! Entity tax setup and deterministic draft previews.
//!
//! Profiles capture a country, entity kind, period, and an immutable rule
//! snapshot. They reuse the existing exact-decimal tax calculator. A draft
//! neither activates tax codes nor files a return or posts a journal.
//! Taxpayer kind is configuration, never an authorization role.

pub mod catalog;
pub mod copilot;
pub mod service;
pub mod types;

pub use catalog::{catalog, catalog_tx, snapshot, snapshot_tx};
pub use service::{get_profile, preview, save_profile};
pub use types::{EntityKind, SaveTaxProfile, TaxProfile, TaxProfileSnapshot};
