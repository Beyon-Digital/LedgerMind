//! Tenant template base revision — PRD §2.2 tables, unqualified so the same
//! DDL applies into any pool schema or silo `public` (applier pins
//! `search_path` first; Req 12.1). Byte-identical to Alembic head
//! `9f8ba6c899b2_create_tenant_template_tables`.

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
-- Database-scoped extension; WITH SCHEMA pins it into public even when
-- the applier has prefixed a tenant schema onto the search path.
CREATE EXTENSION IF NOT EXISTS "uuid-ossp" WITH SCHEMA public;

-- events — the append-only event log (BIGSERIAL id).
CREATE TABLE events (
    id BIGSERIAL PRIMARY KEY,
    event_id UUID UNIQUE NOT NULL DEFAULT uuid_generate_v4(),
    aggregate_type VARCHAR(63) NOT NULL,
    aggregate_id UUID NOT NULL,
    version INT NOT NULL,
    event_type VARCHAR(63) NOT NULL,
    data JSONB NOT NULL,
    metadata JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_aggregate_version UNIQUE (aggregate_id, version)
);
CREATE INDEX idx_events_search ON events(aggregate_id, version);

-- chart_of_accounts — current-balance ledger accounts.
CREATE TABLE chart_of_accounts (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    account_number VARCHAR(31) UNIQUE NOT NULL,
    account_name VARCHAR(127) NOT NULL,
    account_type VARCHAR(63) NOT NULL,
    current_balance NUMERIC(28, 4) NOT NULL DEFAULT 0.0000,
    is_active BOOLEAN NOT NULL DEFAULT TRUE
);

-- projected_ledger_entries — double-entry projection rows.
CREATE TABLE projected_ledger_entries (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    source_event_id UUID NOT NULL,
    journal_entry_id UUID NOT NULL,
    account_id UUID NOT NULL REFERENCES chart_of_accounts(id),
    debit_amount NUMERIC(28, 4) NOT NULL DEFAULT 0.0000,
    credit_amount NUMERIC(28, 4) NOT NULL DEFAULT 0.0000,
    description TEXT,
    posted_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX idx_ledger_accounts ON projected_ledger_entries(account_id, posted_at);

-- bridge_messages — firm-to-firm communications.
CREATE TABLE bridge_messages (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    originating_firm_id UUID NOT NULL,
    sender_id UUID NOT NULL,
    message_body TEXT NOT NULL,
    associated_entity_type VARCHAR(63),
    associated_entity_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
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
DROP TABLE IF EXISTS bridge_messages;
DROP INDEX IF EXISTS idx_ledger_accounts;
DROP TABLE IF EXISTS projected_ledger_entries;
DROP TABLE IF EXISTS chart_of_accounts;
DROP INDEX IF EXISTS idx_events_search;
DROP TABLE IF EXISTS events;
"#,
            )
            .await?;
        Ok(())
    }
}


impl sea_orm_migration::MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260824_000101_create_tenant_template_tables"
    }
}
