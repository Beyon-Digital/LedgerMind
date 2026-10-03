//! E04 — revenue contracts, versions, billing/recognition schedules,
//! credits and the contract event spine (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_revenue.sql` and under
//! `apps/core/src/finance/revenue/migrations/tenant.sql`
//! (`include_str!`ed as `finance::revenue::ddl::TENANT_DDL`).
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
            "m20261003_0000ALLOCATE_create_finance_revenue.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS rev_contracts_guard ON rev_contracts;
            DROP TRIGGER IF EXISTS rev_versions_guard ON rev_contract_versions;
            DROP TRIGGER IF EXISTS rev_obligations_guard ON rev_obligations;
            DROP TRIGGER IF EXISTS rev_billing_guard ON rev_billing_events;
            DROP TRIGGER IF EXISTS rev_occurrences_guard ON rev_recognition_occurrences;
            DROP TRIGGER IF EXISTS rev_contract_events_append ON rev_contract_events;
            DROP TRIGGER IF EXISTS rev_credit_events_append ON rev_credit_events;
            DROP TABLE IF EXISTS rev_contract_events;
            DROP TABLE IF EXISTS rev_recognition_occurrences;
            DROP TABLE IF EXISTS rev_credit_events;
            DROP TABLE IF EXISTS rev_billing_events;
            DROP TABLE IF EXISTS rev_obligations;
            DROP TABLE IF EXISTS rev_contract_versions;
            DROP TABLE IF EXISTS rev_contracts;
            DROP FUNCTION IF EXISTS rev_contract_guard();
            DROP FUNCTION IF EXISTS rev_version_guard();
            DROP FUNCTION IF EXISTS rev_obligation_guard();
            DROP FUNCTION IF EXISTS rev_billing_event_guard();
            DROP FUNCTION IF EXISTS rev_occurrence_guard();
            DROP FUNCTION IF EXISTS rev_append_only();
            "#,
        )
        .await?;
        Ok(())
    }
}
