//! The AI model catalogue and the trigger that keeps it equal to each
//! provider's published list. Additive; the DDL is idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261226_000017_ai_models.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "DROP TRIGGER IF EXISTS ai_providers_sync_models ON global_catalog.ai_providers; \
                 DROP FUNCTION IF EXISTS global_catalog.sync_ai_models_from_provider(); \
                 DROP TABLE IF EXISTS global_catalog.ai_models;",
            )
            .await?;
        Ok(())
    }
}
