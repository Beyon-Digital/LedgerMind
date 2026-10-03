//! E02 — secondary books and accounting-treatment projection (tenant
//! schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261003_0000ALLOCATE_create_finance_books.sql` and under
//! `apps/core/src/finance/books/migrations/tenant.sql`
//! (`include_str!`ed as `finance::books::ddl::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision (requested: `000135`) before
//! registering.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261003_0000ALLOCATE_create_finance_books.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS book_treatment_rules_append_only ON book_treatment_rules;
            DROP TRIGGER IF EXISTS book_effect_sources_append_only ON book_effect_sources;
            DROP TRIGGER IF EXISTS book_initializations_append_only ON book_initializations;
            DROP TRIGGER IF EXISTS book_treatment_maps_guard ON book_treatment_maps;
            DROP TRIGGER IF EXISTS book_treatment_maps_no_delete ON book_treatment_maps;
            DROP FUNCTION IF EXISTS books_append_only();
            DROP FUNCTION IF EXISTS books_map_guard();
            DROP TABLE IF EXISTS book_initializations;
            DROP TABLE IF EXISTS book_effect_sources;
            DROP TABLE IF EXISTS book_treatment_rules;
            DROP TABLE IF EXISTS book_treatment_maps;
            ALTER TABLE books DROP COLUMN IF EXISTS policy_version;
            ALTER TABLE books DROP COLUMN IF EXISTS currency;
            "#,
        )
        .await?;
        Ok(())
    }
}
