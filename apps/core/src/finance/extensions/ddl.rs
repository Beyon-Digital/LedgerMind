//! Tenant-schema DDL for the extensions lane — the canonical SQL lives
//! beside this file and is the byte-identical proposal under
//! `docs/finance-os/proposals/X05/migrations/` (tenant_template).

/// `extension_packs` + `extension_pack_config_rows` +
/// `extension_activations` (registry, effective-dated config,
/// append-only activation log).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
