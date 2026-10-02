//! P11 — migration operator tenant tables: `migration_operations`,
//! `migration_event_map`, `migration_parity_reports` (handoff §18).
//! The DDL body is `include_str!`'d from the adjacent `.sql` file,
//! byte-identical to `apps/core/src/finance/migration/migrations/tenant.sql`
//! — fully idempotent because both the module's `ddl::TENANT_DDL` and
//! this registered revision apply the same text.
//!
//! Requested id: tenant_template `000121` (next free per the rollout
//! brief). No `CREATE INDEX CONCURRENTLY` — every statement is safe
//! inside the transactional tenant migration applier (§18.3).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m20261002_0000ALLOCATE_create_migration_tables.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS migration_parity_reports;
DROP TABLE IF EXISTS migration_event_map;
DROP TABLE IF EXISTS migration_operations;
"#,
            )
            .await?;
        Ok(())
    }
}
