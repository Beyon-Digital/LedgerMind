//! Perf revision: per-account keyset composite index (forward-only).
//!
//! Adds:
//!   * `idx_ledger_account_posted_id` projected_ledger_entries(account_id, posted_at, id)
//!     — the `/api/v1/ledger/{number}/page` walk: `WHERE account_id = ? AND
//!     (posted_at, id) < cursor ORDER BY posted_at DESC, id DESC LIMIT n`.
//!     The existing `idx_ledger_accounts (account_id, posted_at)` cannot
//!     satisfy the `id` tiebreak, so Postgres must sort every matching row
//!     before limiting — for a deep account history each page re-reads and
//!     re-sorts the whole prefix. With `id` inside the key the page is a
//!     bounded index range scan (EXPLAIN verified in
//!     `reads_integration::account_ledger_pages_over_500_rows`).
//!
//! `idx_ledger_accounts` is kept — the general-ledger report's
//! `posted_at < start` opening-balance aggregate and account activity queries
//! still use it (and the golden schema fixtures cover it).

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
CREATE INDEX IF NOT EXISTS idx_ledger_account_posted_id
    ON projected_ledger_entries (account_id, posted_at, id);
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
DROP INDEX IF EXISTS idx_ledger_account_posted_id;
"#,
            )
            .await
            .map(|_| ())
    }
}
