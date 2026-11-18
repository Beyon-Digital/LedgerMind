//! Super-user admin console tables (global catalog side): `admin_audit_log`,
//! `plans`, `plan_prices`, `tenant_subscriptions`, `ai_providers`.
//!
//! The DDL lives in the adjacent `.sql` file and is idempotent. Nothing here
//! alters an existing table, so the frozen golden schema fixtures
//! (`tests/golden/schema_catalog.json`) stay a strict subset of the result.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!("m20261114_000005_admin_platform.sql"))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS global_catalog.tenant_subscriptions;
DROP TABLE IF EXISTS global_catalog.plan_prices;
DROP TABLE IF EXISTS global_catalog.plans;
DROP TABLE IF EXISTS global_catalog.ai_providers;
DROP TRIGGER IF EXISTS admin_audit_log_no_update ON global_catalog.admin_audit_log;
DROP TABLE IF EXISTS global_catalog.admin_audit_log;
DROP FUNCTION IF EXISTS global_catalog.admin_audit_log_immutable();
"#,
            )
            .await?;
        Ok(())
    }
}
