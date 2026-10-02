use sea_orm_migration::prelude::*;

/// P03 — identity directory + recorded provisioning (global catalog side).
///
/// Controller integration: rename this file to the allocated revision id
/// (next global ≈ `m<date>_000003_identity_directory.rs`), replace the
/// `__ALLOCATE__` marker in `name()` with that same id, and register the
/// module in `apps/core/migrations/global_catalog/src/lib.rs`.
///
/// The DDL is identical to `apps/core/src/finance/identity/migrations/catalog.sql`
/// (the module's embedded copy used by tests and the provisioning driver).
pub struct Migration;

impl sea_orm_migration::MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261002_000003_identity_directory"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DO $$ BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
                   WHERE n.nspname = 'global_catalog' AND t.typname = 'organization_lifecycle') THEN
        CREATE TYPE global_catalog.organization_lifecycle AS ENUM ('ACTIVE', 'ARCHIVED');
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
                   WHERE n.nspname = 'global_catalog' AND t.typname = 'organization_role') THEN
        CREATE TYPE global_catalog.organization_role AS ENUM (
            'ORGANIZATION_OWNER', 'ORGANIZATION_ADMIN', 'ORGANIZATION_MEMBER');
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
                   WHERE n.nspname = 'global_catalog' AND t.typname = 'entity_status') THEN
        CREATE TYPE global_catalog.entity_status AS ENUM (
            'PROVISIONING', 'ACTIVE', 'SUSPENDED', 'ARCHIVED');
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
                   WHERE n.nspname = 'global_catalog' AND t.typname = 'membership_status') THEN
        CREATE TYPE global_catalog.membership_status AS ENUM ('ACTIVE', 'SUSPENDED', 'ENDED');
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
                   WHERE n.nspname = 'global_catalog' AND t.typname = 'provisioning_state') THEN
        CREATE TYPE global_catalog.provisioning_state AS ENUM (
            'RECORDED', 'PROVISIONING', 'FAILED', 'ACTIVE');
    END IF;
    IF NOT EXISTS (SELECT 1 FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace
                   WHERE n.nspname = 'global_catalog' AND t.typname = 'principal_status') THEN
        CREATE TYPE global_catalog.principal_status AS ENUM ('ACTIVE', 'SUSPENDED', 'REVOKED');
    END IF;
END $$;

CREATE TABLE IF NOT EXISTS global_catalog.organizations (
    id UUID PRIMARY KEY,
    name VARCHAR(255) NOT NULL,
    lifecycle global_catalog.organization_lifecycle NOT NULL DEFAULT 'ACTIVE',
    version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS global_catalog.organization_memberships (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    organization_id UUID NOT NULL REFERENCES global_catalog.organizations (id),
    user_id UUID NOT NULL REFERENCES global_catalog.users (id) ON DELETE CASCADE,
    role global_catalog.organization_role NOT NULL,
    status global_catalog.membership_status NOT NULL DEFAULT 'ACTIVE',
    version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_organization_user UNIQUE (organization_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_organization_memberships_user
    ON global_catalog.organization_memberships (user_id);

CREATE TABLE IF NOT EXISTS global_catalog.provisioning_operations (
    id UUID PRIMARY KEY,
    operation VARCHAR(64) NOT NULL,
    requester_identity UUID NOT NULL,
    requester_issuer VARCHAR(255) NOT NULL,
    idempotency_key VARCHAR(128) NOT NULL,
    request_digest VARCHAR(64) NOT NULL,
    request_payload JSONB NOT NULL,
    state global_catalog.provisioning_state NOT NULL DEFAULT 'RECORDED',
    completed_steps TEXT[] NOT NULL DEFAULT '{}',
    result_organization_id UUID,
    result_entity_id UUID,
    result_tenant_id UUID,
    failure_code VARCHAR(64),
    failure_detail VARCHAR(400),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at TIMESTAMPTZ,
    CONSTRAINT unique_requester_operation_key
        UNIQUE (requester_identity, operation, idempotency_key)
);
CREATE INDEX IF NOT EXISTS idx_provisioning_operations_requester
    ON global_catalog.provisioning_operations (requester_identity);

CREATE TABLE IF NOT EXISTS global_catalog.legal_entity_directory (
    entity_id UUID PRIMARY KEY,
    organization_id UUID NOT NULL REFERENCES global_catalog.organizations (id),
    tenant_id UUID NOT NULL UNIQUE REFERENCES global_catalog.tenants (id),
    display_name VARCHAR(255) NOT NULL,
    status global_catalog.entity_status NOT NULL DEFAULT 'PROVISIONING',
    provisioning_operation_id UUID REFERENCES global_catalog.provisioning_operations (id),
    config_version INTEGER NOT NULL DEFAULT 1,
    version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_legal_entity_directory_org
    ON global_catalog.legal_entity_directory (organization_id);
CREATE INDEX IF NOT EXISTS idx_legal_entity_directory_status
    ON global_catalog.legal_entity_directory (status);

CREATE TABLE IF NOT EXISTS global_catalog.service_principals (
    id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES global_catalog.legal_entity_directory (entity_id),
    tenant_id UUID NOT NULL REFERENCES global_catalog.tenants (id),
    display_name VARCHAR(255) NOT NULL,
    granted_capabilities TEXT[] NOT NULL,
    credential_ref VARCHAR(255) NOT NULL,
    status global_catalog.principal_status NOT NULL DEFAULT 'ACTIVE',
    expires_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_service_principals_entity
    ON global_catalog.service_principals (entity_id);
CREATE INDEX IF NOT EXISTS idx_service_principals_tenant
    ON global_catalog.service_principals (tenant_id);

CREATE TABLE IF NOT EXISTS global_catalog.entity_memberships (
    id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    entity_id UUID NOT NULL REFERENCES global_catalog.legal_entity_directory (entity_id),
    user_id UUID REFERENCES global_catalog.users (id) ON DELETE CASCADE,
    service_principal_id UUID REFERENCES global_catalog.service_principals (id)
        ON DELETE CASCADE,
    role global_catalog.user_role NOT NULL,
    granted_scopes TEXT[] NOT NULL,
    status global_catalog.membership_status NOT NULL DEFAULT 'ACTIVE',
    authorization_version INTEGER NOT NULL DEFAULT 1,
    tenant_assignment_id UUID UNIQUE
        REFERENCES global_catalog.tenant_assignments (id) ON DELETE SET NULL,
    version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (num_nonnulls(user_id, service_principal_id) = 1)
);
CREATE UNIQUE INDEX IF NOT EXISTS unique_entity_user_membership
    ON global_catalog.entity_memberships (entity_id, user_id) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS unique_entity_principal_membership
    ON global_catalog.entity_memberships (entity_id, service_principal_id)
    WHERE service_principal_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_entity_memberships_user
    ON global_catalog.entity_memberships (user_id);
CREATE INDEX IF NOT EXISTS idx_entity_memberships_principal
    ON global_catalog.entity_memberships (service_principal_id);

-- Forward migration (§5.5): the one-owner restriction is replaced by
-- provisioning_operations.unique_requester_operation_key plus the explicit
-- provision_company command. workspaces::provision keeps its in-code guard.
DROP INDEX IF EXISTS global_catalog.idx_tenants_provisioning_owner;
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
CREATE UNIQUE INDEX IF NOT EXISTS idx_tenants_provisioning_owner
    ON global_catalog.tenants(provisioning_owner) WHERE provisioning_owner IS NOT NULL;
DROP TABLE IF EXISTS global_catalog.entity_memberships;
DROP TABLE IF EXISTS global_catalog.service_principals;
DROP TABLE IF EXISTS global_catalog.legal_entity_directory;
DROP TABLE IF EXISTS global_catalog.provisioning_operations;
DROP TABLE IF EXISTS global_catalog.organization_memberships;
DROP TABLE IF EXISTS global_catalog.organizations;
DROP TYPE IF EXISTS global_catalog.principal_status;
DROP TYPE IF EXISTS global_catalog.provisioning_state;
DROP TYPE IF EXISTS global_catalog.membership_status;
DROP TYPE IF EXISTS global_catalog.entity_status;
DROP TYPE IF EXISTS global_catalog.organization_role;
DROP TYPE IF EXISTS global_catalog.organization_lifecycle;
"#,
            )
            .await?;
        Ok(())
    }
}
