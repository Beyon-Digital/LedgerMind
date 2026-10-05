//! HC09 (measured posting/query optimization): keyset composites on the
//! canonical `book_journal_lines` — the book-scoped counterpart of the
//! `idx_ledger_posted_id` index `m20260929_000110_perf_indexes` added for
//! the legacy `projected_ledger_entries` (forward-only — nothing earlier
//! is edited).
//!
//! Adds:
//!   * `idx_book_journal_lines_book_posted`
//!     book_journal_lines(book_id, posted_at, id)
//!     — `ledger_page` (whole-book DESC keyset walk) currently seq-scans
//!     every line of the book and top-N-sorts 30k+ rows per page
//!     (HC09 evidence: 32 ms EXPLAIN ANALYZE @30k lines). A backward
//!     index scan serves `ORDER BY posted_at DESC, id DESC` plus the
//!     `(posted_at, id) < cursor` predicate with no sort and no offset.
//!   * `idx_book_journal_lines_account_posted`
//!     book_journal_lines(account_id, posted_at, id)
//!     — `account_ledger_page`'s per-account window + opening-balance
//!     aggregate take the same ordered walk inside one account.
//!
//! Both are additive `CREATE INDEX IF NOT EXISTS` — idempotent under the
//! tenant bootstrap replay and invisible to `schema_diff` goldens
//! (assert_covers is fixture ⊆ actual).
//!
//! NOTE for the integrator: the migration ordinal `000152` is the next
//! free number at branch time; if another lane lands a `000152` first,
//! rename this file's prefix and the `mod`/`Box::new` splice in lib.rs —
//! ordering anywhere after `000117` (posting tables) is correct.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
-- Keyset composites: equality on the leading column and a deterministic
-- (posted_at, id) tail — an index range scan serves
-- ORDER BY posted_at DESC, id DESC plus the (posted_at, id) < cursor
-- predicate with no sort node and no offset cost.
CREATE INDEX IF NOT EXISTS idx_book_journal_lines_book_posted
    ON book_journal_lines (book_id, posted_at, id);
CREATE INDEX IF NOT EXISTS idx_book_journal_lines_account_posted
    ON book_journal_lines (account_id, posted_at, id);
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
DROP INDEX IF EXISTS idx_book_journal_lines_account_posted;
DROP INDEX IF EXISTS idx_book_journal_lines_book_posted;
"#,
            )
            .await
            .map(|_| ())
    }
}
