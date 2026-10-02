//! P09 — evidence kernel tenant tables: `evidence_objects`,
//! `evidence_versions`, `evidence_links`, `extraction_runs` + the
//! `evidence_link_kind`/`evidence_link_status` enums (handoff §9). The DDL
//! body is `include_str!`'d from the adjacent `.sql` file, byte-identical
//! to `apps/core/src/finance/evidence/migrations/tenant.sql` — fully
//! idempotent because both the module's `ddl::TENANT_DDL` and this
//! registered revision apply the same text.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m20261002_000119_create_evidence_tables.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS extraction_runs;
DROP TABLE IF EXISTS evidence_links;
DROP TABLE IF EXISTS evidence_versions;
DROP TABLE IF EXISTS evidence_objects;
DROP TYPE IF EXISTS evidence_link_status;
DROP TYPE IF EXISTS evidence_link_kind;
"#,
            )
            .await?;
        Ok(())
    }
}
