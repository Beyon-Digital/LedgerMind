//! O04 — Procurement/stock/bill 2-way + 3-way matching tables (tenant
//! schema, idempotent DDL). Canonical SQL lives byte-identical beside
//! this file in
//! `m20261003_0000ALLOCATE_create_finance_procurement_matching.sql`
//! and under `apps/core/src/finance/procurement/matching/migrations/tenant.sql`
//! (`include_str!`ed as `finance::procurement::matching::ddl::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision before registering (next free:
//! `000139`).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_finance_procurement_matching.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS proc_match_events_append ON proc_match_events;
            DROP TRIGGER IF EXISTS proc_match_consumptions_append ON proc_match_consumptions;
            DROP TRIGGER IF EXISTS proc_match_lines_guard ON proc_match_lines;
            DROP TRIGGER IF EXISTS proc_match_links_guard ON proc_match_links;
            DROP FUNCTION IF EXISTS proc_match_append_only();
            DROP FUNCTION IF EXISTS proc_match_line_guard();
            DROP FUNCTION IF EXISTS proc_match_link_guard();
            DROP TABLE IF EXISTS proc_match_events;
            DROP TABLE IF EXISTS proc_match_consumptions;
            DROP TABLE IF EXISTS proc_match_lines;
            DROP TABLE IF EXISTS proc_match_links;
            DROP TABLE IF EXISTS proc_match_policies;
            "#,
        )
        .await?;
        Ok(())
    }
}
