//! The tenant-schema DDL for the receivables lane — byte-identical to
//! the `m2026MMDD_0000ALLOCATE_receivables_open_items.sql` migration
//! proposed under `docs/finance-os/proposals/C03/migrations/` (the
//! controller allocates the id; this file is the single source of
//! truth the container proofs apply directly).

/// Byte-identical canonical DDL — `include_str!` keeps the proposed
/// migration and the test-applied bytes the same file.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
