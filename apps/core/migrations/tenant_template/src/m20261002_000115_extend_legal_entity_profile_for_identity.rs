//! P03 — extend `legal_entity_profile` with the identity columns the
//! provisioning protocol needs (`organization_id`, `legal_details`).
//!
//! The table itself is owned by `m20261002_000114` (P04): PK `entity_id`,
//! NOT NULL `legal_name`, FK'd `primary_book_id`. This revision is the
//! registered counterpart of
//! `apps/core/src/finance/identity/migrations/tenant.sql` — the
//! provisioning driver re-applies that ALTER idempotently at the
//! schema-expand step, so both orders converge (handoff §5.5).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
ALTER TABLE legal_entity_profile
    ADD COLUMN IF NOT EXISTS organization_id UUID,
    ADD COLUMN IF NOT EXISTS legal_details JSONB NOT NULL DEFAULT '{}'::jsonb;
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
ALTER TABLE legal_entity_profile
    DROP COLUMN IF EXISTS organization_id,
    DROP COLUMN IF EXISTS legal_details;
"#,
            )
            .await?;
        Ok(())
    }
}
