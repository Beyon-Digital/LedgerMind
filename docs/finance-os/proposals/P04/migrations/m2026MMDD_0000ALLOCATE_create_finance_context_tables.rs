//! Proposed tenant_template migration for P04 (book/calendar/dimension
//! + entity profile tables). The controller renames this file to the
//! allocated `m<date>_000114_…` revision inside
//! `apps/core/migrations/tenant_template/src/` and registers it in
//! `lib.rs` + `docs/finance-os/migrations.json` — both controller-owned.
//!
//! The DDL body is `include_str!`'d from the adjacent `.sql` file so the
//! container tests execute byte-identical statements.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();
        conn.execute_unprepared(include_str!(
            "m2026MMDD_0000ALLOCATE_create_finance_context_tables.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
                DROP TABLE IF EXISTS dimension_set_members;
                DROP TABLE IF EXISTS dimension_sets;
                DROP TABLE IF EXISTS dimension_values;
                DROP TABLE IF EXISTS dimension_definitions;
                DROP TABLE IF EXISTS fiscal_periods;
                DROP TABLE IF EXISTS fiscal_years;
                DROP TABLE IF EXISTS book_calendar_guard;
                ALTER TABLE legal_entity_profile
                    DROP CONSTRAINT IF EXISTS legal_entity_profile_primary_book_fk;
                DROP TABLE IF EXISTS books;
                DROP TABLE IF EXISTS legal_entity_profile;
                "#,
            )
            .await?;
        Ok(())
    }
}
