//! Byte-identical tenant DDL — the same file the tenant_template migration
//! proposal (`docs/finance-os/proposals/C05/migrations/`) embeds via
//! `include_str!`. Both apply paths execute `settlements::ddl::TENANT_DDL`
//! directly so the proposal and the lane can never drift.

pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
