//! Append-only entity tax setup revisions. This migration adds configuration
//! storage; it never alters existing tax codes, registrations, or postings.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m20261018_000154_create_tax_profile_revisions.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Err(DbErr::Custom(
            "Tax profile revisions retain audit history; use a reviewed forward migration".into(),
        ))
    }
}
