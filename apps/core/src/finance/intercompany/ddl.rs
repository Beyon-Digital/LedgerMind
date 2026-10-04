//! The lane's idempotent tenant-schema DDL — byte-identical to the
//! `m20261003_000137_create_finance_intercompany` tenant_template proposal
//! (canonical sql under `migrations/`), consumed via `include_str!`.

/// `ic_operations` + lifecycle/append-only triggers + the
/// `account_role_mappings` role-CHECK widening (`INTERCOMPANY_DUE_FROM`,
/// `INTERCOMPANY_DUE_TO`). Idempotent; `#[cfg(test)]` in the parent runs
/// it twice without error.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
