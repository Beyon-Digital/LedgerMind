//! O01 — Employee expense approval + reimbursement tables (tenant schema,
//! idempotent DDL). Canonical SQL lives byte-identical beside this file in
//! `m20261003_000134_create_finance_expenses.sql` and under
//! `apps/core/src/finance/expenses/migrations/tenant.sql`
//! (`include_str!`ed as `finance::expenses::ddl::TENANT_DDL`).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!("m20261003_000134_create_finance_expenses.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TABLE IF EXISTS expense_claim_events;
            DROP TABLE IF EXISTS expense_card_clearings;
            DROP TABLE IF EXISTS expense_claim_receipts;
            DROP TABLE IF EXISTS expense_claim_lines;
            DROP TABLE IF EXISTS expense_claims;
            DROP TABLE IF EXISTS expense_policy_rates;
            DROP TABLE IF EXISTS expense_policy_profiles;
            DROP FUNCTION IF EXISTS expense_append_only();
            DROP FUNCTION IF EXISTS expense_claim_guard();
            DROP FUNCTION IF EXISTS expense_clearing_guard();
            DROP FUNCTION IF EXISTS expense_profile_guard();
            DROP FUNCTION IF EXISTS expense_line_guard();
            "#,
        )
        .await?;
        Ok(())
    }
}
