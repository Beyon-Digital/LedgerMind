//! The service's tenant DDL — byte-identical to the proposed migration
//! (`docs/finance-os/proposals/K03/migrations/m2026MMDD_000131_create_recon_tables.sql`).
//! The controller's migration registry loads this module's SQL through
//! `include_str!`; the container suite applies it directly for proofs.

/// Tenant DDL for the reconciliation service (sessions, match
/// lifecycle, adjustments, session/match audit spines, staleness
/// trigger on `bank_statement_lines`).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
