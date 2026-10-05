//! HC05 — `worker_heartbeats` tenant table: the worker fleet's
//! liveness/schema-epoch surface. Byte-identical to the appended block in
//! `apps/core/src/finance/jobs/migrations/tenant.sql` — fully idempotent
//! (`IF NOT EXISTS` everywhere), so the revision is safe to replay over
//! schemas that already applied the module DDL directly.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m20261005_000152_create_worker_heartbeats.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS worker_heartbeats;
"#,
            )
            .await?;
        Ok(())
    }
}
