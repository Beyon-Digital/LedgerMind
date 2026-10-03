//! The matching lane's tenant DDL, byte-identical to the migration
//! proposal under `docs/finance-os/proposals/O04/migrations/` — the
//! container suite boots it through this constant and the controller
//! verifies the canonical SQL against the proposal file.

/// Tenant-schema DDL for the O04 match ledger (`proc_match_*` tables +
/// guards). Idempotent; applies inside the tenant bootstrap's
/// search_path transaction.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
