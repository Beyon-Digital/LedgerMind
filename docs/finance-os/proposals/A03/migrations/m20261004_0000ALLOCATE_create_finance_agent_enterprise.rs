//! A03 — controlled specialist-agent + automation profile tables
//! (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261004_0000ALLOCATE_create_finance_agent_enterprise.sql` and under
//! `apps/core/src/finance/copilot/enterprise/migrations/tenant.sql`
//! (`include_str!`ed as `finance::copilot::enterprise::ddl::TENANT_DDL`).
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
            "m20261004_0000ALLOCATE_create_finance_agent_enterprise.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS agent_automations_guard ON agent_automations;
            DROP TRIGGER IF EXISTS agent_eval_datasets_guard ON agent_eval_datasets;
            DROP TRIGGER IF EXISTS agent_eval_cases_guard ON agent_eval_cases;
            DROP TRIGGER IF EXISTS agent_eval_runs_guard ON agent_eval_runs;
            DROP TABLE IF EXISTS agent_eval_runs;
            DROP TABLE IF EXISTS agent_eval_cases;
            DROP TABLE IF EXISTS agent_eval_datasets;
            DROP TABLE IF EXISTS agent_automations;
            DROP FUNCTION IF EXISTS agent_automations_guard();
            DROP FUNCTION IF EXISTS agent_eval_datasets_guard();
            DROP FUNCTION IF EXISTS agent_eval_cases_guard();
            DROP FUNCTION IF EXISTS agent_eval_runs_guard();
            "#,
        )
        .await?;
        Ok(())
    }
}
