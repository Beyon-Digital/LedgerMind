//! Canonical tenant-schema DDL for the enterprise agent lane
//! (`include_str!`ed — the proposed tenant_template migration is
//! byte-identical).

/// `agent_automations`, `agent_eval_datasets`, `agent_eval_cases`,
/// `agent_eval_runs` + the row-guard triggers. Idempotent — safe to
/// re-apply (`IF NOT EXISTS`, `DROP TRIGGER IF EXISTS` before create).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
