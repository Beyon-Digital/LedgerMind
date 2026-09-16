//! Fold-in revision: the AI copilot table set (`ai_*`).
//!
//! Previously these existed only as SQLAlchemy metadata (`copilot/tables.py`)
//! materialized ad hoc by test fixtures. The re-baseline versions them
//! (Req 12.3), dependency order: suggestions/proposals (standalone) → chat
//! sessions → chat turns (FK sessions) → automation definitions → automation
//! runs (FK definitions) → action audit.

use sea_orm_migration::async_trait;
use sea_orm_migration::sea_orm::DbErr;
use sea_orm_migration::sea_orm::ConnectionTrait;
use sea_orm_migration::{MigrationTrait, SchemaManager};

pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
-- ai_suggestions — advisory copilot outputs.
CREATE TABLE ai_suggestions (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    capability VARCHAR(31) NOT NULL,
    suggestion_type VARCHAR(31) NOT NULL,
    created_by_user_id UUID NOT NULL,
    payload JSONB NOT NULL,
    proposed_amount NUMERIC(28, 4),
    status VARCHAR(15) NOT NULL DEFAULT 'PENDING',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ai_reconciliation_proposals — advisory bank↔system matches.
CREATE TABLE ai_reconciliation_proposals (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    bank_transaction_id UUID NOT NULL,
    matched_system_entity_id UUID NOT NULL,
    match_confidence NUMERIC(5, 4) NOT NULL,
    proposed_amount NUMERIC(28, 4),
    created_by_user_id UUID NOT NULL,
    outcome VARCHAR(15) NOT NULL DEFAULT 'PENDING',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ai_chat_sessions — persisted conversational threads.
CREATE TABLE ai_chat_sessions (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    owner_user_id UUID NOT NULL,
    title VARCHAR(255),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ai_chat_turns — turns inside a session; stable per-session ordering.
CREATE TABLE ai_chat_turns (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    session_id UUID NOT NULL REFERENCES ai_chat_sessions(id) ON DELETE CASCADE,
    turn_index INT NOT NULL,
    user_message TEXT NOT NULL,
    assistant_answer TEXT NOT NULL,
    proposed_action VARCHAR(63),
    action_outcome VARCHAR(31),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_session_turn_index UNIQUE (session_id, turn_index)
);
CREATE INDEX idx_ai_chat_turns_session ON ai_chat_turns(session_id, turn_index);

-- ai_automation_definitions — persisted reusable workflows.
CREATE TABLE ai_automation_definitions (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    owner_user_id UUID NOT NULL,
    name VARCHAR(255) NOT NULL,
    trigger JSONB NOT NULL,
    steps JSONB NOT NULL,
    action JSONB NOT NULL,
    required_scope VARCHAR(63),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ai_automation_runs — one record per execution.
CREATE TABLE ai_automation_runs (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    definition_id UUID NOT NULL REFERENCES ai_automation_definitions(id) ON DELETE CASCADE,
    status VARCHAR(15) NOT NULL,
    submitted_action_ref UUID,
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ
);
CREATE INDEX idx_ai_automation_runs_definition ON ai_automation_runs(definition_id);

-- ai_action_audit — append-only attribution of every AI action
-- (append-only at the application layer; carries no credential values and no
-- prompt/completion text).
CREATE TABLE ai_action_audit (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    tenant_id UUID NOT NULL,
    user_id UUID NOT NULL,
    capability VARCHAR(31) NOT NULL,
    action_kind VARCHAR(31) NOT NULL,
    operation_ref VARCHAR(63),
    lm_invocation_ref VARCHAR(63),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_ai_action_audit_tenant ON ai_action_audit(tenant_id, created_at);
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP INDEX IF EXISTS idx_ai_action_audit_tenant;
DROP TABLE IF EXISTS ai_action_audit;
DROP INDEX IF EXISTS idx_ai_automation_runs_definition;
DROP TABLE IF EXISTS ai_automation_runs;
DROP TABLE IF EXISTS ai_automation_definitions;
DROP INDEX IF EXISTS idx_ai_chat_turns_session;
DROP TABLE IF EXISTS ai_chat_turns;
DROP TABLE IF EXISTS ai_chat_sessions;
DROP TABLE IF EXISTS ai_reconciliation_proposals;
DROP TABLE IF EXISTS ai_suggestions;
"#,
            )
            .await?;
        Ok(())
    }
}


impl sea_orm_migration::MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260824_000104_create_ai_tables"
    }
}
