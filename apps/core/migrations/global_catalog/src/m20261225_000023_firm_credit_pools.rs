//! A firm's shared AI credit pool. Additive; the DDL is idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261225_000023_firm_credit_pools.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE global_catalog.ai_credit_ledger DROP COLUMN IF EXISTS pool_firm_id; DROP TABLE IF EXISTS global_catalog.firm_credit_pools;",
            )
            .await?;
        Ok(())
    }
}
