//! C02 — commercial document kernel tenant tables (handoff §10.2):
//! `commercial_document_series`, `commercial_series_counters`,
//! `commercial_headers_v2`, `commercial_lines_v2`,
//! `commercial_line_taxes`, `commercial_document_schedules`,
//! `commercial_document_credits`, `commercial_document_payments`,
//! `commercial_document_fulfillments`, plus the write-once guard
//! functions/triggers (`commercial_header_guard`,
//! `commercial_line_guard`, `commercial_line_tax_guard`,
//! `commercial_counter_guard`, `commercial_schedule_guard`,
//! `commercial_fulfillment_guard`).
//!
//! The DDL body is `include_str!`'d from the adjacent `.sql` file,
//! byte-identical to
//! `apps/core/src/finance/commercial/documents/migrations/tenant.sql`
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
                "m2026MMDD_0000ALLOCATE_create_commercial_documents_v2.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS commercial_document_payments;
DROP TABLE IF EXISTS commercial_document_fulfillments;
DROP TABLE IF EXISTS commercial_document_credits;
DROP TABLE IF EXISTS commercial_document_schedules;
DROP TABLE IF EXISTS commercial_line_taxes;
DROP TABLE IF EXISTS commercial_lines_v2;
DROP TABLE IF EXISTS commercial_headers_v2;
DROP TABLE IF EXISTS commercial_series_counters;
DROP TABLE IF EXISTS commercial_document_series;
DROP FUNCTION IF EXISTS commercial_fulfillment_guard();
DROP FUNCTION IF EXISTS commercial_schedule_guard();
DROP FUNCTION IF EXISTS commercial_counter_guard();
DROP FUNCTION IF EXISTS commercial_line_tax_guard();
DROP FUNCTION IF EXISTS commercial_line_guard();
DROP FUNCTION IF EXISTS commercial_header_guard();
"#,
            )
            .await?;
        Ok(())
    }
}
