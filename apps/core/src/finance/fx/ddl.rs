//! The lane's tenant-schema DDL — byte-identical to the proposed
//! tenant_template migration under
//! `docs/finance-os/proposals/E01/migrations/`. Container tests apply this
//! constant directly; the controller registers the same bytes.

/// Idempotent tenant DDL for the FX lane (rate store, conversion spine,
/// revaluation schedules, role-vocabulary widening, guards).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
