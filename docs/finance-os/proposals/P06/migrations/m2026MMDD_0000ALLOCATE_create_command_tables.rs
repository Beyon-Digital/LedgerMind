//! P06 — command kernel tables (tenant side).
//!
//! `command_receipts` (one row per operation+idempotency key — the
//! byte-stable recorded outcome), `command_effects` (deterministic effect
//! identities per committed command), and `command_audit_events` (every
//! accepted/rejected command plus replay/recovery observations). The DDL
//! body is `include_str!`'d from the adjacent `.sql` file, byte-identical
//! to `apps/core/src/finance/commands/migrations/tenant.sql` — the
//! statements are idempotent so bootstrap and `ddl.rs` converge.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m2026MMDD_0000ALLOCATE_create_command_tables.sql"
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
