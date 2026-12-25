//! Calls made through the AI relay. Additive; the DDL is idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261225_000034_relay_call_records.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "DROP TABLE IF EXISTS global_catalog.relay_record_purge; \
                 DROP TABLE IF EXISTS global_catalog.relay_call_records; \
                 DROP FUNCTION IF EXISTS global_catalog.relay_call_records_guard();",
            )
            .await?;
        Ok(())
    }
}
