//! Tenant-schema DDL for the simulation lane — byte-identical to the
//! canonical `migrations/tenant.sql` the controller registers.

/// `simulation_*` scenario state tables, the storage-level
/// `app.simulation_run` authoritative-write guard, and the append-only
/// triggers.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
