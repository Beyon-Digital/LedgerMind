//! E07 — Close, reopen, and source-versioned control orchestration
//! (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261004_0000ALLOCATE_create_finance_close.sql` and under
//! `apps/core/src/finance/close/migrations/tenant.sql`
//! (`include_str!`ed as `finance::close::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision (requested: `000148`) before
//! registering.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261004_0000ALLOCATE_create_finance_close.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS close_snapshots_append_only ON close_readiness_snapshots;
            DROP TRIGGER IF EXISTS close_results_append_only ON close_readiness_results;
            DROP TRIGGER IF EXISTS close_signoffs_append_only ON close_signoffs;
            DROP TRIGGER IF EXISTS close_run_evidence_append_only ON close_run_evidence;
            DROP TRIGGER IF EXISTS close_invalidations_append_only ON close_invalidations;
            DROP TRIGGER IF EXISTS close_def_checks_append_only ON close_definition_checks;
            DROP TRIGGER IF EXISTS close_definitions_guard ON close_definitions;
            DROP TRIGGER IF EXISTS close_definitions_no_delete ON close_definitions;
            DROP TRIGGER IF EXISTS close_runs_guard ON close_runs;
            DROP TRIGGER IF EXISTS close_runs_no_delete ON close_runs;
            DROP TRIGGER IF EXISTS close_period_epochs_guard ON close_period_epochs;
            DROP TRIGGER IF EXISTS close_period_epochs_no_delete ON close_period_epochs;
            DROP FUNCTION IF EXISTS close_append_only();
            DROP FUNCTION IF EXISTS close_definitions_guard();
            DROP FUNCTION IF EXISTS close_runs_guard();
            DROP FUNCTION IF EXISTS close_period_epochs_guard();
            DROP TABLE IF EXISTS close_definitions;
            DROP TABLE IF EXISTS close_definition_checks;
            DROP TABLE IF EXISTS close_runs;
            DROP TABLE IF EXISTS close_readiness_snapshots;
            DROP TABLE IF EXISTS close_readiness_results;
            DROP TABLE IF EXISTS close_signoffs;
            DROP TABLE IF EXISTS close_run_evidence;
            DROP TABLE IF EXISTS close_invalidations;
            DROP TABLE IF EXISTS close_period_epochs;
            "#,
        )
        .await?;
        Ok(())
    }
}
