//! Canonical per-tenant DDL for the migration operator. The registered
//! tenant migration copies `migrations/tenant.sql` byte-identically (the
//! proposal pair under `docs/finance-os/rollout/P11/migrations/`); the
//! `#[path]`-include container fixtures apply this const directly.

/// The tenant-schema DDL: operation ledger + event classification map +
/// parity reports. All statements idempotent — safe under re-application.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
