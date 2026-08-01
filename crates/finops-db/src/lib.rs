//! Persistence layer for the unified FinOps backend.

mod config;
pub mod entities;
mod error;
pub mod migrations;
mod migrator;
pub mod provisioning;
mod registry;
mod tenant;
pub mod tenant_repository;

pub use config::{DbSettings, GLOBAL_CATALOG_PREFIX, TENANT_POOL_PREFIX, load_settings};
pub use error::PersistenceError;
pub use migrator::{
    GlobalCatalogMigrator, SILO_SCHEMA, TenantTemplateMigrator, upgrade_global_catalog,
    upgrade_tenant_template,
};
pub use registry::{Registry, build_registry};
pub use tenant::{ENTERPRISE_SILO, ResolvedTarget, STARTUP_POOL, resolve_target, tenant_txn};
