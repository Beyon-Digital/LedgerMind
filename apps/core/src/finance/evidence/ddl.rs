//! Canonical DDL statements for the evidence kernel.
//!
//! The SQL files under `migrations/` are the single source of truth: the
//! proposals crate the controller allocates copies them byte-identically,
//! and these `include_str!` constants apply the same text in tests and at
//! runtime bootstrap.

/// Tenant-schema DDL — applied to every tenant (pool or silo).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
