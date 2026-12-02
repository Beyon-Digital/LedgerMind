//! Managed AI credits: provider pricing columns, `ai_credit_accounts` and the
//! append-only `ai_credit_ledger` in `global_catalog`. Additive; the DDL is
//! idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261202_000012_ai_credits.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "DROP TABLE IF EXISTS global_catalog.ai_credit_ledger; \
                 DROP FUNCTION IF EXISTS global_catalog.reject_ai_credit_ledger_mutation(); \
                 DROP TABLE IF EXISTS global_catalog.ai_credit_accounts; \
                 ALTER TABLE global_catalog.ai_providers \
                 DROP CONSTRAINT IF EXISTS ck_ai_providers_credit_rates, \
                 DROP COLUMN IF EXISTS input_credits_per_1k, \
                 DROP COLUMN IF EXISTS output_credits_per_1k, \
                 DROP COLUMN IF EXISTS credit_multiplier;",
            )
            .await?;
        Ok(())
    }
}
