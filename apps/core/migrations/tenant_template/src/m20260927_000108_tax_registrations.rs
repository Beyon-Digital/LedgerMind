//! Fold-in revision: `tenant_tax_registrations` — the record of which bundled
//! tax packs a tenant has enabled for which jurisdiction — plus the
//! pack-provenance columns on `tax_codes` and the registration/jurisdiction
//! attribution columns on `tax_postings`.
//!
//! Unqualified DDL — the applier pins `search_path` to the target tenant
//! schema first, so each tenant receives its own copy (Req 12.1 posture).

use sea_orm_migration::async_trait;
use sea_orm_migration::sea_orm::ConnectionTrait;
use sea_orm_migration::sea_orm::DbErr;
use sea_orm_migration::{MigrationTrait, SchemaManager};

pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
-- tenant_tax_registrations — one row per enabled (pack, jurisdiction): the
-- tenant's filing identity (registration_number), the descriptor version the
-- codes were materialized from, and the role→account_number map chosen at
-- enable time. A registration is disabled, never deleted — its codes and
-- postings keep referencing it.
CREATE TABLE tenant_tax_registrations (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    pack_id VARCHAR(63) NOT NULL,
    pack_version VARCHAR(31) NOT NULL,
    jurisdiction VARCHAR(63) NOT NULL,
    registration_number VARCHAR(63) NOT NULL DEFAULT '',
    account_map JSONB NOT NULL DEFAULT '{}',
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    enabled_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    disabled_at TIMESTAMPTZ,
    upgraded_from_version VARCHAR(31),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (pack_id, jurisdiction)
);
CREATE INDEX idx_tenant_tax_registrations_active
    ON tenant_tax_registrations(is_active, pack_id);

-- Pack provenance on tax codes — NULL for hand-authored codes.
ALTER TABLE tax_codes
    ADD COLUMN pack_id VARCHAR(63),
    ADD COLUMN pack_version VARCHAR(31),
    ADD COLUMN registration_id UUID REFERENCES tenant_tax_registrations(id);
CREATE INDEX idx_tax_codes_registration ON tax_codes(registration_id, code);

-- Registration/jurisdiction attribution on tax postings — NULL for postings
-- whose code was hand-authored.
ALTER TABLE tax_postings
    ADD COLUMN registration_id UUID,
    ADD COLUMN jurisdiction VARCHAR(63) NOT NULL DEFAULT '';
CREATE INDEX idx_tax_postings_registration
    ON tax_postings(registration_id, posted_at);
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP INDEX IF EXISTS idx_tax_postings_registration;
ALTER TABLE tax_postings DROP COLUMN jurisdiction, DROP COLUMN registration_id;
DROP INDEX IF EXISTS idx_tax_codes_registration;
ALTER TABLE tax_codes DROP COLUMN registration_id, DROP COLUMN pack_version, DROP COLUMN pack_id;
DROP INDEX IF EXISTS idx_tenant_tax_registrations_active;
DROP TABLE IF EXISTS tenant_tax_registrations;
"#,
            )
            .await?;
        Ok(())
    }
}

impl sea_orm_migration::MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260927_000108_tax_registrations"
    }
}
