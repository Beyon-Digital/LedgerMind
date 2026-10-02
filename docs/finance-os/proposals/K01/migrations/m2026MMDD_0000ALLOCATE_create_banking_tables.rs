//! K01 — banking tenant tables: `bank_accounts`, `bank_imports`,
//! `bank_import_rows`, `bank_statement_lines` (handoff §12.1).
//! The DDL body is `include_str!`'d from the adjacent `.sql` file,
//! byte-identical to
//! `apps/core/src/finance/banking/migrations/tenant.sql`
//! — fully idempotent because both the module's `ddl::TENANT_DDL` and
//! this registered revision apply the same text.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m2026MMDD_0000ALLOCATE_create_banking_tables.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS bank_statement_lines;
DROP TABLE IF EXISTS bank_import_rows;
DROP TABLE IF EXISTS bank_imports;
DROP TABLE IF EXISTS bank_accounts;
DROP FUNCTION IF EXISTS banking_line_guard();
DROP FUNCTION IF EXISTS banking_staged_row_guard();
DROP FUNCTION IF EXISTS banking_import_guard();
DROP FUNCTION IF EXISTS banking_account_guard();
DROP FUNCTION IF EXISTS banking_append_only();
DROP FUNCTION IF EXISTS banking_row_guard();
"#,
            )
            .await?;
        Ok(())
    }
}
