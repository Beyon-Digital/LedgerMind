//! X05 — trusted extension/country-pack registry tables (tenant schema,
//! idempotent DDL). Canonical SQL lives byte-identical beside this file
//! in
//! `m20261003_0000ALLOCATE_create_finance_extensions.sql` and under
//! `apps/core/src/finance/extensions/migrations/tenant.sql`
//! (`include_str!`ed as `finance::extensions::ddl::TENANT_DDL`).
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
            "m20261003_0000ALLOCATE_create_finance_extensions.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS extension_activations_no_delete ON extension_activations;
            DROP TRIGGER IF EXISTS extension_activations_no_update ON extension_activations;
            DROP TRIGGER IF EXISTS extension_config_rows_no_delete ON extension_pack_config_rows;
            DROP TRIGGER IF EXISTS extension_config_rows_guard ON extension_pack_config_rows;
            DROP TRIGGER IF EXISTS extension_packs_guard ON extension_packs;
            DROP FUNCTION IF EXISTS extension_activations_append_only();
            DROP FUNCTION IF EXISTS extension_config_rows_append_only();
            DROP FUNCTION IF EXISTS extension_config_rows_guard();
            DROP FUNCTION IF EXISTS extension_packs_guard();
            DROP TABLE IF EXISTS extension_activations;
            DROP TABLE IF EXISTS extension_pack_config_rows;
            DROP TABLE IF EXISTS extension_packs;
            "#,
        )
        .await?;
        Ok(())
    }
}
