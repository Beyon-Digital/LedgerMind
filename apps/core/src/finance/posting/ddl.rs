//! Canonical tenant-schema DDL for the posting projections — applied by the
//! container suite and proposed byte-identically as the next tenant_template
//! migration (see `docs/finance-os/proposals/P07/registration.md`).

pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
