//! Generic billing interface tables in `global_catalog`: registered billing
//! principals, account entitlements and credit-grant idempotency keys.
//! Additive; the DDL is idempotent.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261219_000013_billing_interface.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "DROP TABLE IF EXISTS global_catalog.credit_grant_keys; \
                 DROP TABLE IF EXISTS global_catalog.account_entitlements; \
                 DROP TABLE IF EXISTS global_catalog.billing_principals;",
            )
            .await?;
        Ok(())
    }
}
