//! The DDL this module owns, embedded so tests and provisioning drivers can
//! apply it before (or alongside) the controller-registered migration in
//! `docs/finance-os/proposals/P05/migrations/`. The registered revision runs
//! the identical text — keep them byte-identical (same pattern as
//! `finance::identity::ddl`).

/// `global_catalog.authorization_claims` + its state enum (§19.1).
pub const CATALOG_DDL: &str = include_str!(
    "../../../../../docs/finance-os/proposals/P05/migrations/m2026MMDD_0000ALLOCATE_create_authorization_claims.sql"
);
