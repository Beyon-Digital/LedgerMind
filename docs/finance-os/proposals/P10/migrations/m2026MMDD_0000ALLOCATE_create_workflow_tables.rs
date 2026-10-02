//! P10 — workflow kernel tenant tables (handoff §8/§16/§17): the
//! `policy_effect`/`policy_set_status`/`approval_state`/
//! `approval_step_decision`/`work_item_status`/`action_preview_status`
//! enums, `policy_sets`, `policy_rules`, `policy_decisions`, `approvals`,
//! `approval_steps`, `work_items`, `action_previews` plus the
//! append-only/frozen-binding/legal-transition trigger functions. The DDL
//! body is `include_str!`'d from the adjacent `.sql` file, byte-identical
//! to `apps/core/src/finance/workflow/migrations/tenant.sql` — fully
//! idempotent (enum `DO` blocks, `IF NOT EXISTS`, `CREATE OR REPLACE`
//! functions, `DROP TRIGGER IF EXISTS` before create) because both the
//! module's `ddl::WORKFLOW_TENANT_DDL` and this registered revision apply
//! the same text.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m2026MMDD_0000ALLOCATE_create_workflow_tables.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TRIGGER IF EXISTS action_previews_guard ON action_previews;
DROP TRIGGER IF EXISTS work_items_guard ON work_items;
DROP TRIGGER IF EXISTS approvals_guard ON approvals;
DROP TRIGGER IF EXISTS policy_sets_guard ON policy_sets;
DROP TRIGGER IF EXISTS approval_steps_append_only ON approval_steps;
DROP TRIGGER IF EXISTS policy_decisions_append_only ON policy_decisions;
DROP TRIGGER IF EXISTS policy_rules_append_only ON policy_rules;
DROP TABLE IF EXISTS action_previews;
DROP TABLE IF EXISTS work_items;
DROP TABLE IF EXISTS approval_steps;
DROP TABLE IF EXISTS approvals;
DROP TABLE IF EXISTS policy_decisions;
DROP TABLE IF EXISTS policy_rules;
DROP TABLE IF EXISTS policy_sets;
DROP FUNCTION IF EXISTS workflow_preview_guard;
DROP FUNCTION IF EXISTS workflow_work_item_guard;
DROP FUNCTION IF EXISTS workflow_approval_guard;
DROP FUNCTION IF EXISTS workflow_policy_set_guard;
DROP FUNCTION IF EXISTS workflow_append_only;
DROP TYPE IF EXISTS action_preview_status;
DROP TYPE IF EXISTS work_item_status;
DROP TYPE IF EXISTS approval_step_decision;
DROP TYPE IF EXISTS approval_state;
DROP TYPE IF EXISTS policy_set_status;
DROP TYPE IF EXISTS policy_effect;
"#,
            )
            .await?;
        Ok(())
    }
}
