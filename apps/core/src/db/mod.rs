//! Data plane: engine registry, tier-driven tenant routing, provisioning, and
//! bootstrap.
//!
//! Port of `finops_api.db.{config, connection_resolver, provisioning,
//! bootstrap}` onto SeaORM/sqlx pools with transaction-scoped `search_path`
//! tenant scoping (see `design.md` §5.1).

pub mod bootstrap;
pub mod provision;
pub mod provisioner;
pub mod registry;
pub mod routing;

pub use bootstrap::{bootstrap, BootstrapResult};
pub use provision::ProvisionResult;
pub use provision::provision_startup_pool_tenant;
pub use provisioner::apply_tenant_template;
pub use registry::DbRegistry;
pub use routing::{with_tenant_connection, Target};
