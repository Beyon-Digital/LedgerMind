//! Fold-in revision: financial-engine tables (`tax_codes`, `tax_postings`,
//! `media_objects`) for the taxation/accounting engine and media bucket.
//!
//! Unqualified DDL — the applier pins `search_path` to the target tenant
//! schema first, so each tenant receives its own copy (Req 12.1 posture).

use sea_orm_migration::async_trait;
use sea_orm_migration::sea_orm::DbErr;
use sea_orm_migration::sea_orm::ConnectionTrait;
use sea_orm_migration::{MigrationTrait, SchemaManager};

pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
-- tax_codes — per-tenant tax definitions; `components` holds
-- [{name, rate, account_number, compound}] with `rate` a percent string.
CREATE TABLE tax_codes (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    code VARCHAR(31) UNIQUE NOT NULL,
    name VARCHAR(127) NOT NULL,
    jurisdiction VARCHAR(63) NOT NULL DEFAULT '',
    inclusive BOOLEAN NOT NULL DEFAULT FALSE,
    components JSONB NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- tax_postings — auditable tax detail per committed journal line, written by
-- the journal projection inside the same transaction as the event append.
CREATE TABLE tax_postings (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    source_event_id UUID NOT NULL,
    journal_entry_id UUID NOT NULL,
    account_id UUID REFERENCES chart_of_accounts(id),
    tax_code VARCHAR(31) NOT NULL,
    component_name VARCHAR(63) NOT NULL,
    direction VARCHAR(7) NOT NULL,
    -- Expanded-line index of the taxed base line; (journal_entry_id,
    -- taxed_line_seq) identifies one taxed input line so a multi-component
    -- tax counts its base once in reports.
    taxed_line_seq INTEGER NOT NULL DEFAULT 0,
    base_amount NUMERIC(28, 4) NOT NULL,
    tax_amount NUMERIC(28, 4) NOT NULL,
    posted_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX idx_tax_postings_code ON tax_postings(tax_code, posted_at);
CREATE INDEX idx_tax_postings_journal ON tax_postings(journal_entry_id);

-- media_objects — per-tenant media bucket registry; the row IS the ownership
-- proof (tenant-scoped lookups only, mirroring tenant_documents).
CREATE TABLE media_objects (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    bucket TEXT NOT NULL,
    object_key TEXT NOT NULL,
    content_type VARCHAR(255) NOT NULL,
    size_bytes BIGINT NOT NULL,
    checksum_sha256 VARCHAR(64) NOT NULL,
    original_filename TEXT,
    uploaded_by_user_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_media_object_location UNIQUE (bucket, object_key)
);
CREATE INDEX idx_media_objects_created ON media_objects(created_at);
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
DROP INDEX IF EXISTS idx_media_objects_created;
DROP TABLE IF EXISTS media_objects;
DROP INDEX IF EXISTS idx_tax_postings_journal;
DROP INDEX IF EXISTS idx_tax_postings_code;
DROP TABLE IF EXISTS tax_postings;
DROP TABLE IF EXISTS tax_codes;
"#,
            )
            .await?;
        Ok(())
    }
}


impl sea_orm_migration::MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260919_000105_create_finance_tables"
    }
}
