//! X01 — deterministic financial controls + observability tables
//! (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_controls.sql` and under
//! `apps/core/src/finance/controls/migrations/tenant.sql`
//! (`include_str!`ed as `finance::controls::ddl::TENANT_DDL`).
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
            "m20261003_0000ALLOCATE_create_finance_controls.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS control_definitions_guard ON control_definitions;
            DROP TRIGGER IF EXISTS control_policies_guard ON control_threshold_policies;
            DROP TRIGGER IF EXISTS control_policies_no_delete ON control_threshold_policies;
            DROP TRIGGER IF EXISTS control_evaluations_no_update ON control_evaluations;
            DROP TRIGGER IF EXISTS control_evaluations_no_delete ON control_evaluations;
            DROP TRIGGER IF EXISTS control_findings_guard ON control_findings;
            DROP TABLE IF EXISTS control_findings;
            DROP TABLE IF EXISTS control_evaluations;
            DROP TABLE IF EXISTS control_threshold_policies;
            DROP TABLE IF EXISTS control_definitions;
            DROP FUNCTION IF EXISTS control_definitions_guard();
            DROP FUNCTION IF EXISTS control_policies_guard();
            DROP FUNCTION IF EXISTS control_policies_append_only();
            DROP FUNCTION IF EXISTS control_evaluations_append_only();
            DROP FUNCTION IF EXISTS control_findings_guard();
            "#,
        )
        .await?;
        Ok(())
    }
}
