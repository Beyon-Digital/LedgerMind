//! P07 — book-aware posting projection tables (tenant side).
//!
//! `book_journals` (posted journal headers with deterministic identity and
//! the covering fiscal period they were gated through), `book_journal_lines`
//! (the exact posted lines — transaction and functional amounts, account,
//! dimension set, tax snapshot), and `book_heads` (the transactional
//! per-book commit watermark). The DDL body is `include_str!`'d from the
//! adjacent `.sql` file, byte-identical to
//! `apps/core/src/finance/posting/migrations/tenant.sql` — the statements
//! are idempotent so bootstrap and `ddl.rs` converge.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m2026MMDD_0000ALLOCATE_create_posting_tables.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS book_journal_lines;
DROP TABLE IF EXISTS book_journals;
DROP TABLE IF EXISTS book_heads;
"#,
            )
            .await?;
        Ok(())
    }
}
