//! X03 — temporal report snapshots: the `temporal_snapshot_manifests`
//! append-only manifest store plus the
//! `temporal_manifests_append_only` trigger function and its two
//! triggers (handoff §15.2). The DDL body is `include_str!`'d from the
//! adjacent `.sql` file, byte-identical to
//! `apps/core/src/finance/temporal/migrations/tenant.sql` — fully
//! idempotent (`IF NOT EXISTS`, `CREATE OR REPLACE` function,
//! `DROP TRIGGER IF EXISTS` before create) because both the module's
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
                "m2026MMDD_0000ALLOCATE_create_finance_temporal.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TRIGGER IF EXISTS temporal_manifests_no_update ON temporal_snapshot_manifests;
DROP TRIGGER IF EXISTS temporal_manifests_no_delete ON temporal_snapshot_manifests;
DROP TABLE IF EXISTS temporal_snapshot_manifests;
DROP FUNCTION IF EXISTS temporal_manifests_append_only;
"#,
            )
            .await?;
        Ok(())
    }
}
