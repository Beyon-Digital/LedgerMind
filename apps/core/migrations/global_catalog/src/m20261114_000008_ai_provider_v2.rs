//! AI providers v2: `wire_api` (chat_completions | responses) and `preset`
//! columns on `global_catalog.ai_providers`.
//!
//! The DDL lives in the adjacent `.sql` file and is idempotent. It only adds
//! columns and checks, so the frozen golden schema fixtures stay a strict
//! subset.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261114_000008_ai_provider_v2.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE global_catalog.ai_providers \
                 DROP CONSTRAINT IF EXISTS ck_ai_providers_wire_api, \
                 DROP CONSTRAINT IF EXISTS ck_ai_providers_preset_len, \
                 DROP COLUMN IF EXISTS wire_api, \
                 DROP COLUMN IF EXISTS preset;",
            )
            .await?;
        Ok(())
    }
}
