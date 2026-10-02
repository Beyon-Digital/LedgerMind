//! P08 — job substrate tenant tables: `job_state`/`delivery_state`/
//! `inbox_state`/`effect_state` enums, `outbox_events` + `outbox_deliveries`,
//! `inbox_messages`, `jobs`, `external_effects`, `dead_letters` (handoff §7,
//! contracts/v1/lock-order-and-transactions.md). The DDL body is
//! `include_str!`'d from the adjacent `.sql` file, byte-identical to
//! `apps/core/src/finance/jobs/migrations/tenant.sql` — fully idempotent
//! (enum `DO` blocks, `IF NOT EXISTS`) because both the module's
//! `ddl::JOBS_TENANT_DDL` and this registered revision apply the same text.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m2026MMDD_0000ALLOCATE_create_job_substrate_tables.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS dead_letters;
DROP TABLE IF EXISTS external_effects;
DROP TABLE IF EXISTS inbox_messages;
DROP TABLE IF EXISTS jobs;
DROP TABLE IF EXISTS outbox_deliveries;
DROP TABLE IF EXISTS outbox_events;
DROP TYPE IF EXISTS effect_state;
DROP TYPE IF EXISTS inbox_state;
DROP TYPE IF EXISTS delivery_state;
DROP TYPE IF EXISTS job_state;
"#,
            )
            .await?;
        Ok(())
    }
}
