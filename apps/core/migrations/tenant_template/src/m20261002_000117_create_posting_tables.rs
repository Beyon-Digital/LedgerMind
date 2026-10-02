//! P07 — posting kernel tenant tables: `book_heads`, `book_journals`,
//! `book_journal_lines` (handoff §18, contracts/v1/command-envelope.md).
//! The DDL body is `include_str!`'d from the adjacent `.sql` file,
//! byte-identical to
//! `apps/core/src/finance/posting/migrations/tenant.sql` — fully
//! idempotent because both the module's `ddl::TENANT_DDL` and this
//! registered revision apply the same text.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m20261002_000117_create_posting_tables.sql"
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
