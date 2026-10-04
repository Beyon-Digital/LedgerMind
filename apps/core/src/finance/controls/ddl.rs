//! Canonical tenant-schema DDL for the controls lane (`include_str!`ed —
//! the proposed tenant_template migration is byte-identical).

/// `include_str!`ed tenant DDL — the migration proposal references this
/// file's bytes verbatim.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
