//! Durable Copilot run tables (Task 7A).
//!
//! New additive tables — no existing table or column is touched. Dependency
//! order: conversations → messages/runs (FK conversations) → run events /
//! tool calls / write proposals (FK runs). `ai_messages.run_id` stays
//! unconstrained so a user message can persist before its run row exists in
//! the same transaction (FK added inline, nullable).

use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::ConnectionTrait;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
-- ai_conversations — durable owner-scoped threads.
CREATE TABLE ai_conversations (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    owner_user_id UUID NOT NULL,
    title VARCHAR(255),
    status VARCHAR(15) NOT NULL DEFAULT 'ACTIVE',
    summary TEXT,
    -- Watermark: every ai_messages row at-or-before this one is already
    -- folded into `summary`; the rolling fold resumes strictly after it.
    summary_through_message_id UUID,
    archived_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_ai_conversations_owner_updated
    ON ai_conversations(owner_user_id, updated_at DESC, id DESC);

-- ai_messages — one row per conversation message (user/assistant/tool).
CREATE TABLE ai_messages (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    conversation_id UUID NOT NULL REFERENCES ai_conversations(id) ON DELETE CASCADE,
    run_id UUID,
    role VARCHAR(15) NOT NULL,
    content JSONB NOT NULL,
    context_refs JSONB NOT NULL DEFAULT '[]'::jsonb,
    attachment_ids JSONB NOT NULL DEFAULT '[]'::jsonb,
    model_id VARCHAR(127),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_ai_messages_conversation
    ON ai_messages(conversation_id, created_at, id);

-- ai_runs — one durable execution per user message.
CREATE TABLE ai_runs (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    conversation_id UUID NOT NULL REFERENCES ai_conversations(id) ON DELETE CASCADE,
    status VARCHAR(23) NOT NULL,
    mode VARCHAR(15) NOT NULL,
    provider_id VARCHAR(63),
    model_id VARCHAR(127),
    last_sequence BIGINT NOT NULL DEFAULT 0,
    step_budget INT NOT NULL DEFAULT 16,
    tool_call_budget INT NOT NULL DEFAULT 8,
    token_budget BIGINT,
    tokens_used BIGINT NOT NULL DEFAULT 0,
    steps_used INT NOT NULL DEFAULT 0,
    deadline TIMESTAMPTZ,
    error JSONB,
    idempotency_key VARCHAR(255),
    proposed_by_user_id UUID NOT NULL,
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
-- Idempotent run creation: a retry with the same key returns the same run.
CREATE UNIQUE INDEX idx_ai_runs_idempotency
    ON ai_runs(conversation_id, idempotency_key) WHERE idempotency_key IS NOT NULL;
CREATE INDEX idx_ai_runs_conversation ON ai_runs(conversation_id, started_at DESC, id DESC);
CREATE INDEX idx_ai_runs_status ON ai_runs(status) WHERE finished_at IS NULL;

-- ai_run_events — the replay source of truth for streaming/resume.
CREATE TABLE ai_run_events (
    run_id UUID NOT NULL REFERENCES ai_runs(id) ON DELETE CASCADE,
    sequence BIGINT NOT NULL,
    event_type VARCHAR(63) NOT NULL,
    data JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT pk_ai_run_events PRIMARY KEY (run_id, sequence)
);

-- ai_tool_calls — stable, auditable record per provider tool call.
CREATE TABLE ai_tool_calls (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    run_id UUID NOT NULL REFERENCES ai_runs(id) ON DELETE CASCADE,
    name VARCHAR(127) NOT NULL,
    provider_call_id VARCHAR(127),
    arguments JSONB NOT NULL,
    status VARCHAR(20) NOT NULL,
    result JSONB,
    audit_id UUID,
    error_code VARCHAR(63),
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at TIMESTAMPTZ
);
CREATE INDEX idx_ai_tool_calls_run ON ai_tool_calls(run_id, started_at, id);

-- ai_write_proposals — effect-gated write intents awaiting human approval.
CREATE TABLE ai_write_proposals (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    run_id UUID NOT NULL REFERENCES ai_runs(id) ON DELETE CASCADE,
    tool_call_id UUID NOT NULL REFERENCES ai_tool_calls(id) ON DELETE CASCADE,
    tool VARCHAR(127) NOT NULL,
    payload JSONB NOT NULL,
    target JSONB,
    status VARCHAR(15) NOT NULL DEFAULT 'pending',
    proposed_by_user_id UUID NOT NULL,
    resolved_by_user_id UUID,
    resolved_at TIMESTAMPTZ,
    expires_at TIMESTAMPTZ,
    execution_audit_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_ai_write_proposals_pending
    ON ai_write_proposals(run_id) WHERE status = 'pending';
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "DROP TABLE IF EXISTS ai_write_proposals; DROP TABLE IF EXISTS ai_tool_calls; \
                 DROP TABLE IF EXISTS ai_run_events; DROP TABLE IF EXISTS ai_runs; \
                 DROP TABLE IF EXISTS ai_messages; DROP TABLE IF EXISTS ai_conversations;",
            )
            .await?;
        Ok(())
    }
}
