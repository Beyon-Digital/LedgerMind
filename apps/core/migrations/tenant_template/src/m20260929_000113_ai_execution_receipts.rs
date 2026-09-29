//! Execution receipts for approved copilot writes (P0 safety).
//!
//! An approved proposal is an INTENT; `ai_executions` is the durable record
//! of the dispatch itself. Exactly one row per proposal (`execution_id =
//! proposal_id`), inserted inside the same transaction that transitions
//! `proposal → executing` / `run → executing` — an execution can never be
//! claimed without a receipt row existing.
//!
//! State machine: `dispatched` → `committed | failed | ambiguous`.
//! Recovery reads `state` to classify stranded work:
//!   `committed`  — the effect provably landed; settle proposal → executed.
//!   `dispatched` — claimed but no settled receipt: retry is only safe when
//!                  the effect is idempotent under `idempotency_key`
//!                  (command-gate ledger writes dedupe on
//!                  `events.metadata->>'execution_id'`); anything else is
//!                  `ambiguous` → proposal `execution_unknown`, operator
//!                  resolution required — never silently re-dispatch.
//!
//! `ai_runs.cancellation_requested_at` records a cancel that arrived while
//! the run was `executing`: an in-flight approved write cannot be reported
//! cancelled — the request is honored AFTER the write settles (the resume
//! path then transitions cancelled instead of resuming model work).
//!
//! `idx_events_execution_id` is the command-gate dedupe key: two dispatches
//! carrying the same `execution_id` cannot both commit a ledger event.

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
-- ai_executions — one durable receipt per approved-effect dispatch.
CREATE TABLE ai_executions (
    id UUID PRIMARY KEY,                    -- = write_proposals.id
    proposal_id UUID NOT NULL UNIQUE REFERENCES ai_write_proposals(id) ON DELETE CASCADE,
    run_id UUID NOT NULL REFERENCES ai_runs(id) ON DELETE CASCADE,
    tool_call_id UUID NOT NULL REFERENCES ai_tool_calls(id) ON DELETE CASCADE,
    tool VARCHAR(127) NOT NULL,
    -- 'gate': command-gate ledger write (dedupes on execution_id);
    -- 'internal': tenant-DB mutation without a commit-boundary dedupe seam;
    -- 'external': provider-side effect — ambiguous after an unproven crash.
    effect_kind VARCHAR(15) NOT NULL,
    state VARCHAR(15) NOT NULL DEFAULT 'dispatched',
    idempotency_key VARCHAR(255) NOT NULL,
    attempt_count INT NOT NULL DEFAULT 0,
    started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at TIMESTAMPTZ,
    result JSONB,
    audit_id UUID,
    provider_reference VARCHAR(255),
    error JSONB,
    -- recovery classification for a stranded 'dispatched' row:
    -- 'retry_safe' | 'ambiguous' | NULL while unsettled.
    recovery_disposition VARCHAR(15),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_ai_executions_run ON ai_executions(run_id, started_at, id);
CREATE INDEX idx_ai_executions_dispatched
    ON ai_executions(run_id) WHERE state = 'dispatched';

ALTER TABLE ai_runs
    ADD COLUMN cancellation_requested_at TIMESTAMPTZ;

ALTER TABLE ai_write_proposals
    ADD COLUMN execution_id UUID;
-- 'execution_unknown' (17) exceeds the 111-era VARCHAR(15): the ambiguous
-- settle is itself a correctness fix, not a new status.
ALTER TABLE ai_write_proposals
    ALTER COLUMN status TYPE VARCHAR(24);

-- Command-gate dedupe key: a replayed dispatch carrying the same
-- execution_id hits this unique index inside the commit transaction —
-- the event store itself proves whether the first attempt landed.
CREATE UNIQUE INDEX idx_events_execution_id
    ON events ((metadata->>'execution_id'))
    WHERE metadata ? 'execution_id';
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "DROP INDEX IF EXISTS idx_events_execution_id; \
                 ALTER TABLE ai_write_proposals DROP COLUMN IF EXISTS execution_id; \
                 ALTER TABLE ai_runs DROP COLUMN IF EXISTS cancellation_requested_at; \
                 DROP TABLE IF EXISTS ai_executions;",
            )
            .await?;
        Ok(())
    }
}
