//! O03 — Inventory quantities, reservations and weighted-average costing
//! (tenant schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_inventory.sql` and under
//! `apps/core/src/finance/inventory/migrations/tenant.sql`
//! (`include_str!`ed as `finance::inventory::ddl::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision before registering (next free at
//! authoring: `000134`).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_finance_inventory.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS inv_items_guard ON inv_items;
            DROP TRIGGER IF EXISTS inv_warehouses_guard ON inv_warehouses;
            DROP TRIGGER IF EXISTS inv_locations_guard ON inv_locations;
            DROP TRIGGER IF EXISTS inv_source_documents_guard ON inv_source_documents;
            DROP TRIGGER IF EXISTS inv_stock_balances_guard ON inv_stock_balances;
            DROP TRIGGER IF EXISTS inv_reservations_guard ON inv_reservations;
            DROP TRIGGER IF EXISTS inv_transfers_guard ON inv_transfers;
            DROP TRIGGER IF EXISTS inv_movements_append ON inv_stock_movements;
            DROP TRIGGER IF EXISTS inv_layers_append ON inv_valuation_layers;
            DROP TRIGGER IF EXISTS inv_reservation_events_append ON inv_reservation_events;
            DROP TRIGGER IF EXISTS inv_uom_append ON inv_item_uom_conversions;
            DROP TRIGGER IF EXISTS inv_source_lines_append ON inv_source_document_lines;
            DROP FUNCTION IF EXISTS inv_append_only();
            DROP FUNCTION IF EXISTS inv_balance_guard();
            DROP FUNCTION IF EXISTS inv_item_guard();
            DROP FUNCTION IF EXISTS inv_location_guard();
            DROP FUNCTION IF EXISTS inv_reservation_guard();
            DROP FUNCTION IF EXISTS inv_source_document_guard();
            DROP FUNCTION IF EXISTS inv_transfer_guard();
            DROP FUNCTION IF EXISTS inv_warehouse_guard();
            DROP TABLE IF EXISTS inv_valuation_layers;
            DROP TABLE IF EXISTS inv_stock_movements;
            DROP TABLE IF EXISTS inv_stock_balances;
            DROP TABLE IF EXISTS inv_transfers;
            DROP TABLE IF EXISTS inv_reservation_events;
            DROP TABLE IF EXISTS inv_reservations;
            DROP TABLE IF EXISTS inv_source_document_lines;
            DROP TABLE IF EXISTS inv_source_documents;
            DROP TABLE IF EXISTS inv_costing_policies;
            DROP TABLE IF EXISTS inv_locations;
            DROP TABLE IF EXISTS inv_warehouses;
            DROP TABLE IF EXISTS inv_item_uom_conversions;
            DROP TABLE IF EXISTS inv_items;
            "#,
        )
        .await?;
        Ok(())
    }
}
