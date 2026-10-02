//! Canonical tenant DDL for the jobs substrate — `include_str!`'d so the
//! byte stream the container suite executes is identical to the proposed
//! tenant_template migration the controller registers.

/// `outbox_*`, `inbox_messages`, `jobs`, `external_effects`, `dead_letters`
/// + the four state enums. Idempotent — safe to re-apply (enum DO blocks,
///   `IF NOT EXISTS` on tables and indexes).
pub const JOBS_TENANT_DDL: &str = include_str!("migrations/tenant.sql");
