use sea_orm_migration::prelude::*;
#[derive(DeriveMigrationName)]
pub struct Migration;
#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261120_000170_ai_activity_indexes.sql"))
            .await?;
        Ok(())
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX IF NOT EXISTS approvals_ai_idx \
                     ON approvals (entity_id, created_at DESC) \
                     WHERE proposal_ref LIKE 'copilot:%'; \
                 DROP INDEX IF EXISTS ai_action_audit_tool_idx; \
                 DROP INDEX IF EXISTS approvals_decision_idx; \
                 DROP INDEX IF EXISTS policy_decisions_ai_idx; \
                 DROP INDEX IF EXISTS approvals_ai_keyset_idx;",
            )
            .await?;
        Ok(())
    }
}
