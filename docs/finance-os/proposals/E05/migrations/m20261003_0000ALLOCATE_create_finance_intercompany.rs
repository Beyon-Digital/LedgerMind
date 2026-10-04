//! E05 — Intercompany saga and counterpart reconciliation (tenant schema,
//! idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_intercompany.sql` and under
//! `apps/core/src/finance/intercompany/migrations/tenant.sql`
//! (`include_str!`ed as `finance::intercompany::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision (requested: `000137`) before
//! registering.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_finance_intercompany.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS ic_operations_state_guard ON ic_operations;
            DROP TRIGGER IF EXISTS ic_operations_delete_guard ON ic_operations;
            DROP FUNCTION IF EXISTS ic_state_guard();
            DROP FUNCTION IF EXISTS ic_append_only();
            DROP TABLE IF EXISTS ic_operations;
            "#,
        )
        .await?;
        Ok(())
    }
}
