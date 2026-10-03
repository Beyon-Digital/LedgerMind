//! O05 — Projects/budgets/commitments/rates/recurring/WIP/allocations
//! tables (tenant schema, idempotent DDL). Canonical SQL lives
//! byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_projects.sql` and under
//! `apps/core/src/finance/projects/migrations/tenant.sql`
//! (`include_str!`ed as `finance::projects::ddl::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision before registering (next free:
//! `000137`).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_finance_projects.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS proj_recur_events_append ON proj_recur_events;
            DROP TRIGGER IF EXISTS proj_commitment_events_append ON proj_commitment_events;
            DROP TRIGGER IF EXISTS proj_budget_events_append ON proj_budget_events;
            DROP TRIGGER IF EXISTS proj_project_events_append ON proj_project_events;
            DROP TRIGGER IF EXISTS proj_recur_occurrences_guard ON proj_recur_occurrences;
            DROP TRIGGER IF EXISTS proj_recur_templates_guard ON proj_recur_templates;
            DROP TRIGGER IF EXISTS proj_time_entries_guard ON proj_time_entries;
            DROP TRIGGER IF EXISTS proj_commitments_guard ON proj_commitments;
            DROP TRIGGER IF EXISTS proj_budgets_guard ON proj_budgets;
            DROP TRIGGER IF EXISTS proj_projects_guard ON proj_projects;
            DROP FUNCTION IF EXISTS proj_occurrence_guard();
            DROP FUNCTION IF EXISTS proj_recur_template_guard();
            DROP FUNCTION IF EXISTS proj_time_entry_guard();
            DROP FUNCTION IF EXISTS proj_commitment_guard();
            DROP FUNCTION IF EXISTS proj_budget_guard();
            DROP FUNCTION IF EXISTS proj_project_guard();
            DROP FUNCTION IF EXISTS proj_append_only();
            DROP TABLE IF EXISTS proj_allocation_lines;
            DROP TABLE IF EXISTS proj_allocations;
            DROP TABLE IF EXISTS proj_allocation_drivers;
            DROP TABLE IF EXISTS proj_wip_evaluations;
            DROP TABLE IF EXISTS proj_wip_policies;
            DROP TABLE IF EXISTS proj_recur_events;
            DROP TABLE IF EXISTS proj_recur_usage;
            DROP TABLE IF EXISTS proj_recur_occurrences;
            DROP TABLE IF EXISTS proj_recur_template_versions;
            DROP TABLE IF EXISTS proj_recur_templates;
            DROP TABLE IF EXISTS proj_milestones;
            DROP TABLE IF EXISTS proj_rate_version_lines;
            DROP TABLE IF EXISTS proj_rate_versions;
            DROP TABLE IF EXISTS proj_rate_profiles;
            DROP TABLE IF EXISTS proj_cost_entries;
            DROP TABLE IF EXISTS proj_time_entries;
            DROP TABLE IF EXISTS proj_commitment_events;
            DROP TABLE IF EXISTS proj_commitments;
            DROP TABLE IF EXISTS proj_budget_events;
            DROP TABLE IF EXISTS proj_budgets;
            DROP TABLE IF EXISTS proj_project_events;
            DROP TABLE IF EXISTS proj_projects;
            DROP TABLE IF EXISTS proj_cost_centers;
            "#,
        )
        .await?;
        Ok(())
    }
}
