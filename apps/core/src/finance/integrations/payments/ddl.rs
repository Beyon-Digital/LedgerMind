//! `finance::integrations::payments::ddl` — the tenant-schema DDL the
//! migration proposal (docs/finance-os/proposals/K04/migrations) carries,
//! exposed for the container suite's fixture bootstrap. `TENANT_DDL` is
//! the byte-identical canonical SQL under the module.

/// Tenant-schema DDL — creates `provider_connections`,
/// `provider_dispatches`, `provider_events`,
/// `provider_settlement_reports`, `provider_settlement_lines` plus the
/// dispatch-edge guard trigger. Idempotent (DO-block enums,
/// `IF NOT EXISTS`).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
