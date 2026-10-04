//! The lane's tenant DDL — byte-identical to the proposed
//! `tenant_template` migration SQL (`docs/finance-os/proposals/O02/
//! migrations/`). Tests execute this constant against a real tenant
//! schema; the registered migration `include_str!`s the same file.

/// O02 tenant DDL — procurement commitments + partial receipts.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
