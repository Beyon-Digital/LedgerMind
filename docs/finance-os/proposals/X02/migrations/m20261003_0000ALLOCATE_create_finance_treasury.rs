//! X02 — treasury cash positions, deterministic 13-week forecasts, and
//! the suggestion→intent bridge (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_treasury.sql` and under
//! `apps/core/src/finance/treasury/migrations/tenant.sql`
//! (`include_str!`ed as `finance::treasury::ddl::TENANT_DDL`).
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
            "m20261003_0000ALLOCATE_create_finance_treasury.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS tr_cash_accounts_no_update ON treasury_cash_accounts;
            DROP TRIGGER IF EXISTS tr_cash_accounts_no_delete ON treasury_cash_accounts;
            DROP TRIGGER IF EXISTS tr_assumptions_no_update ON treasury_assumptions;
            DROP TRIGGER IF EXISTS tr_assumptions_no_delete ON treasury_assumptions;
            DROP TRIGGER IF EXISTS tr_forecast_runs_no_update ON treasury_forecast_runs;
            DROP TRIGGER IF EXISTS tr_forecast_runs_no_delete ON treasury_forecast_runs;
            DROP TRIGGER IF EXISTS tr_forecast_lines_no_update ON treasury_forecast_lines;
            DROP TRIGGER IF EXISTS tr_forecast_lines_no_delete ON treasury_forecast_lines;
            DROP TRIGGER IF EXISTS tr_scenario_evaluations_no_update ON treasury_scenario_evaluations;
            DROP TRIGGER IF EXISTS tr_scenario_evaluations_no_delete ON treasury_scenario_evaluations;
            DROP TRIGGER IF EXISTS tr_suggestion_events_no_update ON treasury_suggestion_events;
            DROP TRIGGER IF EXISTS tr_suggestion_events_no_delete ON treasury_suggestion_events;
            DROP TRIGGER IF EXISTS tr_suggestions_guard ON treasury_suggestions;
            DROP TABLE IF EXISTS treasury_suggestion_events;
            DROP TABLE IF EXISTS treasury_suggestions;
            DROP TABLE IF EXISTS treasury_scenario_evaluations;
            DROP TABLE IF EXISTS treasury_forecast_lines;
            DROP TABLE IF EXISTS treasury_forecast_runs;
            DROP TABLE IF EXISTS treasury_assumptions;
            DROP TABLE IF EXISTS treasury_cash_accounts;
            DROP FUNCTION IF EXISTS tr_suggestions_guard();
            DROP FUNCTION IF EXISTS tr_append_only();
            "#,
        )
        .await?;
        Ok(())
    }
}
