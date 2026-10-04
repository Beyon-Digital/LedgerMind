//! Tenant-schema DDL for the temporal lane — byte-identical to the
//! canonical `migrations/tenant.sql` the controller registers.

/// `temporal_snapshot_manifests` + append-only guard triggers.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
