//! The lane's tenant-schema DDL — applied identically by the proposed
//! tenant_template migration, the container tests, and any runtime
//! (canonical sql under `migrations/`), consumed via `include_str!`.

/// Byte-identical to
/// `docs/finance-os/proposals/E06/migrations/m20261003_0000ALLOCATE_create_finance_consolidation.sql`.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
