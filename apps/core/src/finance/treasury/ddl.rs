//! `include_str!` — the canonical tenant DDL. Both apply paths execute
//! `treasury::ddl::TENANT_DDL` (the proposed tenant_template migration and
//! the tests-container `#[path]` suite) so the bytes cannot drift.

/// The tenant-schema DDL for the treasury lane.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
