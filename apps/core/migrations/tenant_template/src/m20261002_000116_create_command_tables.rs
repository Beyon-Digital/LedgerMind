//! P06 — command kernel tenant tables: `command_state`/`command_outcome`
//! enums, `command_receipts`, `command_effects`, `command_audit_events`
//! (handoff §6, contracts/v1/command-envelope.md, idempotency-receipt.md,
//! audit-event.md). The DDL body is `include_str!`'d from the adjacent
//! `.sql` file, byte-identical to
//! `apps/core/src/finance/commands/migrations/tenant.sql` — fully
//! idempotent (enum `DO` blocks, `IF NOT EXISTS`) because both the module's
//! `ddl::TENANT_DDL` and this registered revision apply the same text.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m20261002_000116_create_command_tables.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS command_audit_events;
DROP TABLE IF EXISTS command_effects;
DROP TABLE IF EXISTS command_receipts;
DROP TYPE IF EXISTS command_outcome;
DROP TYPE IF EXISTS command_state;
"#,
            )
            .await?;
        Ok(())
    }
}
