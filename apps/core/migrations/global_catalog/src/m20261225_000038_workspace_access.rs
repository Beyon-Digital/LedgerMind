//! Custom workspace roles and API keys. Additive; the DDL is idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261225_000038_workspace_access.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "DROP TABLE IF EXISTS global_catalog.api_keys; \
                 ALTER TABLE global_catalog.entity_memberships DROP COLUMN IF EXISTS custom_role_id; \
                 DROP TABLE IF EXISTS global_catalog.workspace_roles;",
            )
            .await?;
        Ok(())
    }
}
