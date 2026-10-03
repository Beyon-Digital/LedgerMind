//! The E02 tenant-schema DDL — byte-identical to the proposed
//! tenant_template migration under
//! `docs/finance-os/proposals/E02/migrations/` (the controller copies this
//! file verbatim; the container suite executes this same string).

/// Secondary books + treatment-map DDL (idempotent).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
