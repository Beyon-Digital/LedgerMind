//! The DDL this module owns, embedded so tests and the provisioning driver
//! can apply it before (or alongside) the controller-registered migrations
//! in `docs/finance-os/proposals/P03/migrations/`. The registered revision
//! runs the identical text — keep them byte-identical.

/// Global catalog expansion (§5.1): organizations, memberships, entity
/// directory, entity memberships, provisioning operations, service
/// principals — plus the forward drop of the one-owner index.
pub const CATALOG_DDL: &str = include_str!("migrations/catalog.sql");

/// Tenant-local `legal_entity_profile` (§5.2), applied inside each tenant
/// schema at schema-expand step (no-op once the registered tenant migration
/// has created it).
pub const TENANT_DDL: &str = include_str!("migrations/tenant.sql");
