//! Ledger columns for the per-model price a charge used. Additive; the DDL is
//! idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261226_000019_ai_ledger_model_price.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE global_catalog.ai_credit_ledger \
                   DROP COLUMN IF EXISTS rate_cached_input, \
                   DROP COLUMN IF EXISTS cached_prompt_tokens, \
                   DROP COLUMN IF EXISTS price_id;",
            )
            .await?;
        Ok(())
    }
}
