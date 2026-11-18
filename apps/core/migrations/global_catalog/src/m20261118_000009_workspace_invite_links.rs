//! Copy-link workspace invitations (`global_catalog.workspace_invite_links`).
//!
//! The DDL lives in the adjacent `.sql` file and is idempotent. It only adds a
//! table, so the frozen golden schema fixtures stay a strict subset.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261118_000009_workspace_invite_links.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS global_catalog.membership_audit; DROP TABLE IF EXISTS global_catalog.workspace_invite_links;")
            .await?;
        Ok(())
    }
}
