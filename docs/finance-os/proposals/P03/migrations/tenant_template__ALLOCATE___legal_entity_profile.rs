use sea_orm_migration::prelude::*;

/// P03 — tenant-local legal entity profile (handoff §5.2).
///
/// Controller integration: rename to the allocated revision id (next tenant
/// ≈ `m<date>_000114_legal_entity_profile.rs`), replace `__ALLOCATE__` in
/// `name()`, register in `apps/core/migrations/tenant_template/src/lib.rs`.
///
/// Applied per-tenant inside the template transaction — `SET LOCAL
/// search_path TO "<schema>", public` runs first, so the DDL below is
/// intentionally unqualified (mirrors the template revisions above it).
/// Identical text lives in
/// `apps/core/src/finance/identity/migrations/tenant.sql`; the provisioning
/// driver re-applies it IF NOT EXISTS so both orders converge.
pub struct Migration;

impl sea_orm_migration::MigrationName for Migration {
    fn name(&self) -> &str {
        "m__ALLOCATE___legal_entity_profile"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
CREATE TABLE IF NOT EXISTS legal_entity_profile (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    entity_id UUID NOT NULL,
    organization_id UUID NOT NULL,
    display_name VARCHAR(255) NOT NULL,
    legal_details JSONB NOT NULL DEFAULT '{}'::jsonb,
    functional_currency CHAR(3) NOT NULL,
    accounting_timezone VARCHAR(64) NOT NULL,
    country_pack_version VARCHAR(64) NOT NULL DEFAULT 'unassigned',
    profile_version INTEGER NOT NULL DEFAULT 1,
    primary_book_id UUID,
    migration_state VARCHAR(32) NOT NULL DEFAULT 'SEEDED',
    version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS legal_entity_profile;")
            .await?;
        Ok(())
    }
}
