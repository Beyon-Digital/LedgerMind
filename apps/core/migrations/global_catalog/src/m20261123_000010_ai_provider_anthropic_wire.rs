//! Widens `ck_ai_providers_wire_api` to accept `anthropic_messages`.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261123_000010_ai_provider_anthropic_wire.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE global_catalog.ai_providers SET wire_api = 'chat_completions' \
                 WHERE wire_api = 'anthropic_messages'; \
                 ALTER TABLE global_catalog.ai_providers \
                 DROP CONSTRAINT IF EXISTS ck_ai_providers_wire_api; \
                 ALTER TABLE global_catalog.ai_providers \
                 ADD CONSTRAINT ck_ai_providers_wire_api \
                 CHECK (wire_api IN ('chat_completions', 'responses'));",
            )
            .await?;
        Ok(())
    }
}
