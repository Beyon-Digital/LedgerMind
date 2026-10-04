//! E03 — assets, prepaids, accruals + gated lease profiles (tenant
//! schema, idempotent DDL).
//! Canonical SQL lives byte-identical beside this file in
//! `m20261004_0000ALLOCATE_create_finance_assets.sql` and under
//! `apps/core/src/finance/assets/migrations/tenant.sql`
//! (`include_str!`ed as `finance::assets::ddl::TENANT_DDL`).
//!
//! Controller: replace `0000ALLOCATE` in the migration name with the
//! allocated tenant_template revision (requested: `000144`) before
//! registering.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(include_str!(
            "m20261004_0000ALLOCATE_create_finance_assets.sql"
        ))
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            r#"
            DROP TRIGGER IF EXISTS fa_asset_components_append_only ON fa_asset_components;
            DROP TRIGGER IF EXISTS fa_schedule_versions_append_only ON fa_schedule_versions;
            DROP TRIGGER IF EXISTS fa_events_append_only ON fa_events;
            DROP TRIGGER IF EXISTS fa_journal_links_append_only ON fa_journal_links;
            DROP TRIGGER IF EXISTS fa_assets_guard ON fa_assets;
            DROP TRIGGER IF EXISTS fa_assets_no_delete ON fa_assets;
            DROP TRIGGER IF EXISTS fa_deferrals_guard ON fa_deferrals;
            DROP TRIGGER IF EXISTS fa_deferrals_no_delete ON fa_deferrals;
            DROP TRIGGER IF EXISTS fa_schedules_guard ON fa_schedules;
            DROP TRIGGER IF EXISTS fa_schedules_no_delete ON fa_schedules;
            DROP TRIGGER IF EXISTS fa_occurrences_guard ON fa_schedule_occurrences;
            DROP TRIGGER IF EXISTS fa_occurrences_no_delete ON fa_schedule_occurrences;
            DROP TRIGGER IF EXISTS fa_leases_guard ON fa_leases;
            DROP TRIGGER IF EXISTS fa_leases_no_delete ON fa_leases;
            DROP TRIGGER IF EXISTS fa_lease_profiles_guard ON fa_lease_profiles;
            DROP TRIGGER IF EXISTS fa_lease_profiles_no_delete ON fa_lease_profiles;
            DROP FUNCTION IF EXISTS fa_append_only();
            DROP FUNCTION IF EXISTS fa_asset_guard();
            DROP FUNCTION IF EXISTS fa_deferral_guard();
            DROP FUNCTION IF EXISTS fa_schedule_guard();
            DROP FUNCTION IF EXISTS fa_occurrence_guard();
            DROP FUNCTION IF EXISTS fa_lease_guard();
            DROP FUNCTION IF EXISTS fa_profile_guard();
            DROP TABLE IF EXISTS fa_journal_links;
            DROP TABLE IF EXISTS fa_events;
            DROP TABLE IF EXISTS fa_schedule_occurrences;
            DROP TABLE IF EXISTS fa_schedule_versions;
            DROP TABLE IF EXISTS fa_schedules;
            DROP TABLE IF EXISTS fa_leases;
            DROP TABLE IF EXISTS fa_lease_profiles;
            DROP TABLE IF EXISTS fa_deferrals;
            DROP TABLE IF EXISTS fa_asset_components;
            DROP TABLE IF EXISTS fa_assets;
            "#,
        )
        .await?;
        Ok(())
    }
}
