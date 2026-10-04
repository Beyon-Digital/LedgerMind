//! C06 — settlement corrections (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_settlement_corrections.sql` and under
//! `apps/core/src/finance/settlements/corrections/migrations/tenant.sql`
//! (`include_str!`ed as `finance::settlements::corrections::ddl::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision before registering.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_settlement_corrections.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            ALTER TABLE payment_records DROP CONSTRAINT IF EXISTS c06_payment_shape;
            ALTER TABLE payment_events DROP CONSTRAINT IF EXISTS c06_payment_event_kind;
            ALTER TABLE payment_records ADD CONSTRAINT c05_payment_shape_restored CHECK (
                (kind = 'RECEIPT'   AND direction = 'IN'  AND settlement_side = 'AR'
                        AND linked_payment_id IS NULL)
             OR (kind = 'PAYMENT'   AND direction = 'OUT' AND settlement_side = 'AP'
                        AND linked_payment_id IS NULL)
             OR (kind IN ('REFUND','CHARGEBACK')
                        AND direction = 'OUT' AND settlement_side = 'AR'
                        AND linked_payment_id IS NOT NULL)
            );
            ALTER TABLE payment_events ADD CONSTRAINT c05_payment_event_kind_restored
                CHECK (kind IN ('RECORDED','UNAPPLIED_APPLY','ALLOCATION_REVERSED',
                                'REFUNDED','CHARGEBACKED','DUPLICATE_FLAGGED'));
            DROP TABLE IF EXISTS settlement_corrections;
            DROP FUNCTION IF EXISTS sc_append_only();
            "#,
        )
        .await?;
        Ok(())
    }
}
