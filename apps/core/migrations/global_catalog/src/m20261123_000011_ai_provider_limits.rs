//! Adds `max_output_tokens`, `context_window` and `capabilities` to
//! `global_catalog.ai_providers`. Additive; the DDL is idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261123_000011_ai_provider_limits.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE global_catalog.ai_providers \
                 DROP CONSTRAINT IF EXISTS ck_ai_providers_limits, \
                 DROP COLUMN IF EXISTS max_output_tokens, \
                 DROP COLUMN IF EXISTS context_window, \
                 DROP COLUMN IF EXISTS capabilities;",
            )
            .await?;
        Ok(())
    }
}
