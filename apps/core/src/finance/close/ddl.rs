//! The lane's tenant-schema DDL — applied identically by the proposed
//! tenant_template migration, the container tests, and any runtime
//! (canonical sql under `migrations/`), consumed via `include_str!`.

/// Byte-identical to
/// `docs/finance-os/proposals/E07/migrations/m20261004_0000ALLOCATE_create_finance_close.sql`.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
