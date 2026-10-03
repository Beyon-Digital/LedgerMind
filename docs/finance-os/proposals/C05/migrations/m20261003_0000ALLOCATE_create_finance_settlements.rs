//! C05 — settlements money-side tables (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_settlements.sql` and under
//! `apps/core/src/finance/settlements/migrations/tenant.sql`
//! (`include_str!`ed as `finance::settlements::ddl::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision before registering.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_finance_settlements.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TABLE IF EXISTS payment_intent_events;
            DROP TABLE IF EXISTS payment_intents;
            DROP TABLE IF EXISTS payment_events;
            DROP TABLE IF EXISTS payment_records;
            DROP TABLE IF EXISTS payment_source_events;
            DROP FUNCTION IF EXISTS st_append_only();
            DROP FUNCTION IF EXISTS st_payment_guard();
            DROP FUNCTION IF EXISTS st_intent_guard();
            "#,
        )
        .await?;
        Ok(())
    }
}
