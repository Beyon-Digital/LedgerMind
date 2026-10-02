//! The DDL this module owns, embedded so tests and provisioning drivers can
//! apply it before (or alongside) the controller-registered migration in
//! `docs/finance-os/proposals/P05/migrations/`. The registered revision runs
//! the identical text — keep them byte-identical (same pattern as
//! `finance::identity::ddl`).

/// `global_catalog.authorization_claims` + its state enum (§19.1).
pub const CATALOG_DDL: &str = include_str!("migrations/catalog.sql");
