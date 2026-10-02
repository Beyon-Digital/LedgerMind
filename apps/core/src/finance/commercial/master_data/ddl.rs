//! Canonical per-tenant DDL for commercial master data. The registered
//! tenant migration copies `migrations/tenant.sql` byte-identically (the
//! proposal pair under `docs/finance-os/proposals/C01/migrations/`); the
//! `#[path]`-include container fixtures apply this const directly.

/// The tenant-schema DDL: parties + roles + attributes, payment terms,
/// beneficiary details + append-only revisions, units of measure, catalog
/// items, prices, account-role mappings, and the legacy contact map. All
/// statements idempotent — safe under re-application.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
