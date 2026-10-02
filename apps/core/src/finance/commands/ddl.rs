//! Tenant-local DDL for the command kernel tables.
//!
//! Applied inside the tenant schema (pool) or `public` (silo) — the file is
//! byte-identical to the tenant_template migration the controller registers
//! from `docs/finance-os/proposals/P06/migrations/`.

pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
