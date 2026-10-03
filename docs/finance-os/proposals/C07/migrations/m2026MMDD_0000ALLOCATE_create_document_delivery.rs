//! C07 — issued-document render + reliable email delivery tenant tables
//! (handoff §7.5, §25): `delivery_render_artifacts` (content-addressed,
//! append-only render evidence), `delivery_intents` (queued delivery
//! intents pinning document identity + recipient + artifact), and
//! `delivery_attempts` (append-only attempt evidence per leased job),
//! plus the write-once guard functions/triggers
//! (`delivery_artifact_guard`, `delivery_intent_guard`,
//! `delivery_attempt_guard`).
//!
//! The DDL body is `include_str!`'d from the adjacent `.sql` file,
//! byte-identical to
//! `apps/core/src/finance/integrations/document_delivery/migrations/tenant.sql`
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
                "m2026MMDD_0000ALLOCATE_create_document_delivery.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS delivery_attempts;
DROP TABLE IF EXISTS delivery_intents;
DROP TABLE IF EXISTS delivery_render_artifacts;
DROP FUNCTION IF EXISTS delivery_attempt_guard();
DROP FUNCTION IF EXISTS delivery_intent_guard();
DROP FUNCTION IF EXISTS delivery_artifact_guard();
"#,
            )
            .await?;
        Ok(())
    }
}
