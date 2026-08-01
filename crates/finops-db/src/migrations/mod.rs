//! Hand-ported Alembic revisions.
//!
//! Each module is a faithful port of one Legacy Alembic revision. The Global
//! Catalog set is permanently bound to the fixed `global_catalog` schema and
//! therefore schema-qualifies every object it creates, exactly as the Legacy
//! revision and `finops_api.db.tables.global_metadata` do. The tenant-template
//! set is deliberately unqualified so the same versioned migrations apply into
//! any pool schema or silo database.
//!
//! The migrators that drive these migrations land with their own task; the
//! migrations themselves are self-contained and carry no target-selection logic.

pub mod m0001_create_global_catalog;
pub mod m0001_create_tenant_template_tables;
pub mod m0002_enforce_events_append_only;

pub use m0001_create_global_catalog::GLOBAL_CATALOG_SCHEMA;
