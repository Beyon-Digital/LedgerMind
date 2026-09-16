//! Global Catalog migration set — SeaORM re-baseline of Alembic head
//! `96fc22216c32_create_global_catalog_schema`.
//!
//! The DDL is executed as raw SQL so the created objects are byte-identical to
//! the Alembic-built reference (Req 12.2), including PostgreSQL's auto-generated
//! constraint names (`users_email_key`, `tenants_pkey`, …) that the schema-diff
//! fixture pins.

use sea_orm_migration::async_trait;
use sea_orm_migration::sea_orm::DbErr;
use sea_orm_migration::sea_orm::ConnectionTrait;
use sea_orm_migration::{MigrationTrait, SchemaManager};

pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let conn = manager.get_connection();

        conn.execute_unprepared(
            r#"
CREATE EXTENSION IF NOT EXISTS "uuid-ossp";
CREATE SCHEMA IF NOT EXISTS global_catalog;

CREATE TYPE global_catalog.tenant_tier AS ENUM ('STARTUP_POOL', 'ENTERPRISE_SILO');
CREATE TYPE global_catalog.user_role AS ENUM ('SYSTEM_ADMIN', 'COMPANY_OWNER', 'FINANCE_MANAGER', 'DATA_ENTRY', 'EXTERNAL_AUDITOR', 'CA_PARTNER');

CREATE TABLE global_catalog.tenants (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    name VARCHAR(255) NOT NULL,
    tier global_catalog.tenant_tier NOT NULL DEFAULT 'STARTUP_POOL'::global_catalog.tenant_tier,
    db_connection_string TEXT NULL,
    target_schema_name VARCHAR(63) NOT NULL,
    region VARCHAR(31) NOT NULL DEFAULT 'eastus2',
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE global_catalog.users (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    email VARCHAR(255) UNIQUE NOT NULL,
    password_hash VARCHAR(255) NOT NULL,
    first_name VARCHAR(100) NOT NULL,
    last_name VARCHAR(100) NOT NULL,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE global_catalog.tenant_assignments (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    user_id UUID NOT NULL REFERENCES global_catalog.users(id) ON DELETE CASCADE,
    tenant_id UUID NOT NULL REFERENCES global_catalog.tenants(id) ON DELETE CASCADE,
    assigned_role global_catalog.user_role NOT NULL,
    granted_scopes TEXT[] NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_user_tenant_assignment UNIQUE (user_id, tenant_id)
);
CREATE INDEX idx_tenant_assignments_user ON global_catalog.tenant_assignments(user_id);

CREATE TABLE global_catalog.internal_dms (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    channel_key VARCHAR(255) UNIQUE NOT NULL,
    sender_id UUID NOT NULL REFERENCES global_catalog.users(id),
    recipient_id UUID NOT NULL REFERENCES global_catalog.users(id),
    encrypted_payload TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_internal_dms_channel ON global_catalog.internal_dms(channel_key);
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
DROP INDEX IF EXISTS global_catalog.idx_internal_dms_channel;
DROP TABLE IF EXISTS global_catalog.internal_dms;
DROP INDEX IF EXISTS global_catalog.idx_tenant_assignments_user;
DROP TABLE IF EXISTS global_catalog.tenant_assignments;
DROP TABLE IF EXISTS global_catalog.users;
DROP TABLE IF EXISTS global_catalog.tenants;
DROP TYPE IF EXISTS global_catalog.user_role;
DROP TYPE IF EXISTS global_catalog.tenant_tier;
"#,
            )
            .await?;
        Ok(())
    }
}


impl sea_orm_migration::MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260824_000001_create_global_catalog"
    }
}
