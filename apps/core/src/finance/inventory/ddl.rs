//! The tenant-schema bundle for `finance::inventory` — byte-identical to
//! the allocated migration's `up` SQL (the controller folds this file's
//! `TENANT_DDL` into `migrations/tenant_template` with an allocated id).

/// Tenant schema for the inventory lane. Apply inside the tenant
/// transaction after the kernel lane DDLs (it references
/// `chart_of_accounts`, `commercial_headers_v2`, and `book_journals`).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
