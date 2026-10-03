//! K03 — reconciliation service tables (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_reconciliation.sql` and under
//! `apps/core/src/finance/reconciliation/service/migrations/tenant.sql`
//! (`include_str!`ed as
//! `finance::reconciliation::service::ddl::TENANT_DDL`).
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
            "m20261003_0000ALLOCATE_create_finance_reconciliation.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS recon_stale_bank_line ON bank_statement_lines;
            DROP TABLE IF EXISTS recon_adjustments;
            DROP TABLE IF EXISTS recon_match_events;
            DROP TABLE IF EXISTS recon_session_events;
            DROP TABLE IF EXISTS recon_match_lines;
            DROP TABLE IF EXISTS recon_matches;
            DROP TABLE IF EXISTS recon_session_lines;
            DROP TABLE IF EXISTS recon_sessions;
            DROP FUNCTION IF EXISTS recon_stale_on_bank_line();
            DROP FUNCTION IF EXISTS recon_append_only();
            DROP FUNCTION IF EXISTS recon_adjustment_guard();
            DROP FUNCTION IF EXISTS recon_match_guard();
            DROP FUNCTION IF EXISTS recon_session_line_guard();
            DROP FUNCTION IF EXISTS recon_session_guard();
            "#,
        )
        .await?;
        Ok(())
    }
}
