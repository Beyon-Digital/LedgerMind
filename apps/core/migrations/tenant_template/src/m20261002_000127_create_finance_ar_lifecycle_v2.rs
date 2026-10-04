//! C03 — AR open-item lifecycle tables (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261002_000127_create_finance_ar_lifecycle_v2.sql` and under
//! `apps/core/src/finance/receivables/migrations/tenant.sql`
//! (`include_str!`ed as `finance::receivables::ddl::TENANT_DDL`).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261002_000127_create_finance_ar_lifecycle_v2.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TABLE IF EXISTS ar_document_conversions;
            DROP TABLE IF EXISTS ar_open_item_events;
            DROP TABLE IF EXISTS ar_allocation_events;
            DROP TABLE IF EXISTS ar_settlement_sources;
            DROP TABLE IF EXISTS ar_open_items;
            DROP FUNCTION IF EXISTS ar_append_only();
            DROP FUNCTION IF EXISTS ar_open_item_guard();
            DROP FUNCTION IF EXISTS ar_allocation_guard();
            DROP FUNCTION IF EXISTS ar_settlement_guard();
            DROP FUNCTION IF EXISTS ar_conversion_guard();
            DROP TYPE IF EXISTS ar_close_kind;
            DROP TYPE IF EXISTS ar_item_event_kind;
            DROP TYPE IF EXISTS ar_dispute_state;
            DROP TYPE IF EXISTS ar_allocation_kind;
            DROP TYPE IF EXISTS ar_settlement_lifecycle;
            DROP TYPE IF EXISTS ar_settlement_kind;
            DROP TYPE IF EXISTS ar_open_item_lifecycle;
            "#,
        )
        .await?;
        Ok(())
    }
}
