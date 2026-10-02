//! Global Catalog migrator — the single ordered migration set (Req 12.1).

pub use sea_orm_migration::prelude::*;

mod m20260824_000001_create_global_catalog;
mod m20260921_000002_workspaces;
mod m20261002_000003_identity_directory;
mod m20261002_000004_create_authorization_claims;

use m20260824_000001_create_global_catalog::Migration as M20260824_000001;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(M20260824_000001),
            Box::new(m20260921_000002_workspaces::Migration),
            Box::new(m20261002_000003_identity_directory::Migration),
            Box::new(m20261002_000004_create_authorization_claims::Migration),
        ]
    }
}
