//! Per-model AI prices with history (append-only). Additive; the DDL is
//! idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261226_000018_ai_model_prices.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "DROP TABLE IF EXISTS global_catalog.ai_model_prices; \
                 DROP FUNCTION IF EXISTS global_catalog.reject_ai_model_price_mutation();",
            )
            .await?;
        Ok(())
    }
}
