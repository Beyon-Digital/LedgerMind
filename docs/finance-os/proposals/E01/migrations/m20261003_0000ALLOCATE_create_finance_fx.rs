//! E01 — FX settlement, stored rates and revaluation (tenant schema,
//! idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_fx.sql` and under
//! `apps/core/src/finance/fx/migrations/tenant.sql`
//! (`include_str!`ed as `finance::fx::ddl::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision (requested: `000134`) before
//! registering.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_finance_fx.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS fx_revaluation_runs_guard ON fx_revaluation_runs;
            DROP TRIGGER IF EXISTS fx_revaluation_lines_append_only ON fx_revaluation_lines;
            DROP TRIGGER IF EXISTS fx_conversions_append_only ON fx_conversions;
            DROP TRIGGER IF EXISTS fx_rates_append_only ON fx_rates;
            DROP TRIGGER IF EXISTS fx_rate_versions_append_only ON fx_rate_versions;
            DROP FUNCTION IF EXISTS fx_run_guard();
            DROP FUNCTION IF EXISTS fx_append_only();
            DROP TABLE IF EXISTS fx_revaluation_lines;
            DROP TABLE IF EXISTS fx_revaluation_runs;
            DROP TABLE IF EXISTS fx_conversions;
            DROP TABLE IF EXISTS fx_rates;
            DROP TABLE IF EXISTS fx_rate_versions;
            "#,
        )
        .await?;
        Ok(())
    }
}
