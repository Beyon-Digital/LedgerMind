//! Tenant-schema DDL for the workflow kernel — `include_str!`ed so the
//! module carries its own canonical SQL. The controller copies this file
//! byte-identically into the tenant_template migration crate.

/// The complete tenant DDL — idempotent (`DO $$ … duplicate_object` enum
/// guards, `IF NOT EXISTS` everywhere). Applied inside the tenant schema's
/// search_path by the fixture/migrator.
pub const WORKFLOW_TENANT_DDL: &str = include_str!("migrations/tenant.sql");
