//! C01 — commercial master data tenant tables: `parties`, `party_roles`,
//! `party_addresses`, `party_tax_identities`, `party_contact_channels`,
//! `payment_terms`, `beneficiary_details`, `beneficiary_revisions`,
//! `units_of_measure`, `catalog_items`, `prices`, `account_role_mappings`,
//! `legacy_contact_map` (handoff §10.1).
//! The DDL body is `include_str!`'d from the adjacent `.sql` file,
//! byte-identical to
//! `apps/core/src/finance/commercial/master_data/migrations/tenant.sql`
//! — fully idempotent because both the module's `ddl::TENANT_DDL` and
//! this registered revision apply the same text.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m2026MMDD_0000ALLOCATE_create_master_data_tables.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TABLE IF EXISTS legacy_contact_map;
DROP TABLE IF EXISTS account_role_mappings;
DROP TABLE IF EXISTS prices;
DROP TABLE IF EXISTS catalog_items;
DROP TABLE IF EXISTS units_of_measure;
DROP TABLE IF EXISTS beneficiary_revisions;
DROP TABLE IF EXISTS beneficiary_details;
DROP TABLE IF EXISTS payment_terms;
DROP TABLE IF EXISTS party_contact_channels;
DROP TABLE IF EXISTS party_tax_identities;
DROP TABLE IF EXISTS party_addresses;
DROP TABLE IF EXISTS party_roles;
DROP TABLE IF EXISTS parties;
DROP FUNCTION IF EXISTS commercial_append_only();
DROP FUNCTION IF EXISTS commercial_row_guard();
DROP FUNCTION IF EXISTS commercial_beneficiary_guard();
DROP FUNCTION IF EXISTS commercial_role_guard();
"#,
            )
            .await?;
        Ok(())
    }
}
