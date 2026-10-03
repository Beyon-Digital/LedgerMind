//! The lane's tenant DDL. `TENANT_DDL` is `include_str!`ed from
//! `migrations/tenant.sql` — the same bytes proposed to the controller
//! as the `tenant_template` migration under
//! `docs/finance-os/proposals/O05/migrations/`.

/// The complete O05 tenant schema (idempotent).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
