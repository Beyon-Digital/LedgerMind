//! C04 — AP bill/open-item lifecycle tables (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261002_000128_create_finance_ap_lifecycle_v2.sql` and under
//! `apps/core/src/finance/payables/migrations/tenant.sql`
//! (`include_str!`ed as `finance::payables::ddl::TENANT_DDL`).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261002_000128_create_finance_ap_lifecycle_v2.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TABLE IF EXISTS ap_open_item_events;
            DROP TABLE IF EXISTS ap_allocation_events;
            DROP TABLE IF EXISTS ap_settlement_sources;
            DROP TABLE IF EXISTS ap_open_items;
            DROP TABLE IF EXISTS ap_bill_events;
            DROP TABLE IF EXISTS ap_bills;
            DROP FUNCTION IF EXISTS ap_append_only();
            DROP FUNCTION IF EXISTS ap_bill_guard();
            DROP FUNCTION IF EXISTS ap_open_item_guard();
            DROP FUNCTION IF EXISTS ap_settlement_guard();
            "#,
        )
        .await?;
        Ok(())
    }
}
