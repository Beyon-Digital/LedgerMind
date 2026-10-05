//! Canonical per-tenant DDL for the migration operator. The registered
//! tenant migration copies `migrations/tenant.sql` byte-identically (the
//! proposal pair under `docs/finance-os/rollout/P11/migrations/`); the
//! `#[path]`-include container fixtures apply this const directly.

/// The tenant-schema DDL: operation ledger + event classification map +
/// parity reports. All statements idempotent — safe under re-application.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");

/// `to_regclass` probe — does `table` exist in the current search_path?
/// Used to keep every check truthful on partially-provisioned tenants.
pub async fn table_exists(
    tx: &sea_orm::DatabaseTransaction,
    table: &str,
) -> Result<bool, super::error::MigrationError> {
    use sea_orm::ConnectionTrait;
    let row = tx
        .query_one(super::rowutil::stmt(
            "SELECT to_regclass($1)::text AS r",
            vec![table.into()],
        ))
        .await
        .map_err(super::error::MigrationError::storage)?
        .ok_or_else(|| super::error::MigrationError::dependency("regclass_probe"))?;
    super::rowutil::opt_str(&row, "r").map(|o| o.is_some())
}
