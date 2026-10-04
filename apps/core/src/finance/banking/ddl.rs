//! Canonical per-tenant DDL for the banking lane. The registered tenant
//! migration copies `migrations/tenant.sql` byte-identically (the
//! proposal pair under `docs/finance-os/proposals/K01/migrations/`); the
//! `#[path]`-include container fixtures apply this const directly.

/// The tenant-schema DDL: bank accounts, staged imports, staged rows,
/// and committed bank statement lines. All statements idempotent — safe
/// under re-application.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
