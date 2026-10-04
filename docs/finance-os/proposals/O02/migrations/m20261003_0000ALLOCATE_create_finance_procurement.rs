//! O02 — Procurement commitments and partial receipts tables (tenant schema,
//! idempotent DDL). Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_procurement.sql` and under
//! `apps/core/src/finance/procurement/migrations/tenant.sql`
//! (`include_str!`ed as `finance::procurement::ddl::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision before registering (next free:
//! `000134`).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_finance_procurement.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS proc_receipt_events_append ON proc_receipt_events;
            DROP TRIGGER IF EXISTS proc_po_events_append ON proc_po_events;
            DROP TRIGGER IF EXISTS proc_requisition_events_append ON proc_requisition_events;
            DROP TRIGGER IF EXISTS proc_budget_events_append ON proc_budget_events;
            DROP TRIGGER IF EXISTS proc_receipts_guard ON proc_receipts;
            DROP TRIGGER IF EXISTS proc_po_lines_guard ON proc_po_lines;
            DROP TRIGGER IF EXISTS proc_po_guard ON proc_purchase_orders;
            DROP TRIGGER IF EXISTS proc_requisitions_guard ON proc_requisitions;
            DROP TRIGGER IF EXISTS proc_budgets_guard ON proc_budgets;
            DROP FUNCTION IF EXISTS proc_receipt_guard();
            DROP FUNCTION IF EXISTS proc_po_line_guard();
            DROP FUNCTION IF EXISTS proc_po_guard();
            DROP FUNCTION IF EXISTS proc_requisition_guard();
            DROP FUNCTION IF EXISTS proc_budget_guard();
            DROP FUNCTION IF EXISTS proc_append_only();
            DROP TABLE IF EXISTS proc_link_refs;
            DROP TABLE IF EXISTS proc_receipt_events;
            DROP TABLE IF EXISTS proc_receipt_lines;
            DROP TABLE IF EXISTS proc_receipts;
            DROP TABLE IF EXISTS proc_po_events;
            DROP TABLE IF EXISTS proc_po_lines;
            DROP TABLE IF EXISTS proc_purchase_orders;
            DROP TABLE IF EXISTS proc_requisition_events;
            DROP TABLE IF EXISTS proc_requisition_lines;
            DROP TABLE IF EXISTS proc_requisitions;
            DROP TABLE IF EXISTS proc_budget_events;
            DROP TABLE IF EXISTS proc_budgets;
            "#,
        )
        .await?;
        Ok(())
    }
}
