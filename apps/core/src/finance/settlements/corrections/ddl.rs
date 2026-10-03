//! The corrections lane's tenant DDL — byte-identical to the proposed
//! tenant_template migration (`include_str!` keeps the module's canonical
//! copy and the migration file in lock-step). Idempotent: safe to apply
//! after the C05 settlements DDL, which it widens.

/// Tenant-schema DDL for `settlement_corrections` + the widened
/// `payment_records` / `payment_events` CHECKs.
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
