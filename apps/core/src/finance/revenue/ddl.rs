//! Tenant DDL for the revenue lane — applied verbatim by the container
//! fixture; the byte-identical copy under `docs/finance-os/proposals/E04/`
//! is what the controller migrates with.

/// The lane's complete tenant DDL (idempotent).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
