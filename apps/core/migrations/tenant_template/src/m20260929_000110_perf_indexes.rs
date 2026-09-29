//! Perf revision: keyset composite indexes + removal of UNIQUE-duplicate
//! indexes (forward-only — nothing earlier is edited).
//!
//! Adds:
//!   * `idx_ledger_posted_id`    projected_ledger_entries(posted_at, id)
//!     — tenant-wide keyset pages + newest-first activity feeds.
//!   * `idx_media_created_id`    media_objects(created_at, id)
//!     — media keyset paging (replaces offset walks / load-all).
//!   * `idx_ai_suggestions_pending` ai_suggestions(created_at, id)
//!     WHERE status='PENDING' — the bounded pending-review feed.
//!
//! Removes (redundant — it re-scans an existing UNIQUE constraint):
//!   * `idx_ai_chat_turns_session` duplicates UNIQUE(session_id, turn_index).
//!
//! `idx_events_search` is covered by the frozen schema-diff fixtures
//! (apps/core/tests/golden/schema_*.json) and must remain even though it
//! overlaps UNIQUE(aggregate_id, version).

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
-- Redundant duplicate of UNIQUE(session_id, turn_index) — dead weight on
-- every write. idx_events_search stays: the frozen schema fixtures cover it.
DROP INDEX IF EXISTS idx_ai_chat_turns_session;

-- Keyset composites: equality on the leading column(s) and a deterministic
-- (ts, id) tail — an index range scan serves ORDER BY ts DESC, id DESC plus
-- the (ts, id) < cursor predicate with no sort node and no offset cost.
CREATE INDEX IF NOT EXISTS idx_ledger_posted_id
    ON projected_ledger_entries (posted_at, id);
CREATE INDEX IF NOT EXISTS idx_media_created_id
    ON media_objects (created_at, id);
CREATE INDEX IF NOT EXISTS idx_ai_suggestions_pending
    ON ai_suggestions (created_at, id) WHERE status = 'PENDING';
"#,
            )
            .await
            .map(|_| ())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP INDEX IF EXISTS idx_ledger_posted_id;
DROP INDEX IF EXISTS idx_media_created_id;
DROP INDEX IF EXISTS idx_ai_suggestions_pending;

-- Restore the historical duplicate index.
CREATE INDEX IF NOT EXISTS idx_ai_chat_turns_session
    ON ai_chat_turns (session_id, turn_index);
"#,
            )
            .await
            .map(|_| ())
    }
}
