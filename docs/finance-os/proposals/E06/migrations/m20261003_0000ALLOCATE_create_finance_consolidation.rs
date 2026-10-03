//! E06 — Consolidation runs, source manifests and eliminations (tenant schema,
//! idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_consolidation.sql` and under
//! `apps/core/src/finance/consolidation/migrations/tenant.sql`
//! (`include_str!`ed as `finance::consolidation::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision (requested: `000140`) before
//! registering.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_finance_consolidation.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS cons_groups_delete_guard ON cons_groups;
            DROP TRIGGER IF EXISTS cons_groups_state_guard ON cons_groups;
            DROP TRIGGER IF EXISTS cons_members_delete_guard ON cons_group_members;
            DROP TRIGGER IF EXISTS cons_members_state_guard ON cons_group_members;
            DROP TRIGGER IF EXISTS cons_mappings_delete_guard ON cons_mappings;
            DROP TRIGGER IF EXISTS cons_mappings_state_guard ON cons_mappings;
            DROP TRIGGER IF EXISTS cons_rules_delete_guard ON cons_elimination_rules;
            DROP TRIGGER IF EXISTS cons_rules_state_guard ON cons_elimination_rules;
            DROP TRIGGER IF EXISTS cons_runs_no_update ON cons_runs;
            DROP TRIGGER IF EXISTS cons_run_sources_no_update ON cons_run_sources;
            DROP TRIGGER IF EXISTS cons_journals_no_update ON cons_journals;
            DROP TRIGGER IF EXISTS cons_journal_lines_no_update ON cons_journal_lines;
            DROP TRIGGER IF EXISTS cons_elim_entries_no_update ON cons_elimination_entries;
            DROP FUNCTION IF EXISTS cons_append_only();
            DROP FUNCTION IF EXISTS cons_group_guard();
            DROP FUNCTION IF EXISTS cons_member_guard();
            DROP FUNCTION IF EXISTS cons_mapping_guard();
            DROP FUNCTION IF EXISTS cons_rule_guard();
            DROP TABLE IF EXISTS cons_groups;
            DROP TABLE IF EXISTS cons_group_members;
            DROP TABLE IF EXISTS cons_mappings;
            DROP TABLE IF EXISTS cons_elimination_rules;
            DROP TABLE IF EXISTS cons_runs;
            DROP TABLE IF EXISTS cons_run_sources;
            DROP TABLE IF EXISTS cons_journals;
            DROP TABLE IF EXISTS cons_journal_lines;
            DROP TABLE IF EXISTS cons_elimination_entries;
            "#,
        )
        .await?;
        Ok(())
    }
}
