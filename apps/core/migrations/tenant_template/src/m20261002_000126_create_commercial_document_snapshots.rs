//! C02-followup — `commercial_document_snapshots`: the durable,
//! transactional store behind the `commercial-snapshots` evidence
//! locator recorded at issue. `payload` is TEXT so the canonical bytes
//! the `snapshot_digest` was computed over are retrievable verbatim.
//!
//! The DDL body is `include_str!`'d from the adjacent `.sql` file and is
//! also appended to the canonical
//! `apps/core/src/finance/commercial/documents/migrations/tenant.sql`
//! — fully idempotent (`IF NOT EXISTS`).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m20261002_000126_create_commercial_document_snapshots.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS commercial_document_snapshots;")
            .await?;
        Ok(())
    }
}
