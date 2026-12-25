//! Accounting firms, the client summary lane (ADR-0018). Additive; the DDL is
//! idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m20261225_000027_firm_client_summary_lane.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Err(DbErr::Custom(
            "the client summary is refreshed by the worker and needs a reviewed forward migration"
                .into(),
        ))
    }
}
