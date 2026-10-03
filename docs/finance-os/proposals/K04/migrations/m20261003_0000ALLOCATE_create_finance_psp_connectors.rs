//! K04 — PSP connector contract tables (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_psp_connectors.sql` and under
//! `apps/core/src/finance/integrations/payments/migrations/tenant.sql`
//! (`include_str!`ed as
//! `finance::integrations::payments::ddl::TENANT_DDL`).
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
            "m20261003_0000ALLOCATE_create_finance_psp_connectors.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS provider_dispatches_guard ON provider_dispatches;
            DROP FUNCTION IF EXISTS psp_dispatch_guard();
            DROP TABLE IF EXISTS provider_settlement_lines;
            DROP TABLE IF EXISTS provider_settlement_reports;
            DROP TABLE IF EXISTS provider_events;
            DROP TABLE IF EXISTS provider_dispatches;
            DROP TABLE IF EXISTS provider_connections;
            DROP TYPE IF EXISTS psp_settlement_line_status;
            DROP TYPE IF EXISTS psp_settlement_status;
            DROP TYPE IF EXISTS psp_event_apply;
            DROP TYPE IF EXISTS psp_dispatch_reconciliation;
            DROP TYPE IF EXISTS psp_dispatch_state;
            DROP TYPE IF EXISTS psp_connection_status;
            DROP TYPE IF EXISTS psp_connection_mode;
            "#,
        )
        .await?;
        Ok(())
    }
}
