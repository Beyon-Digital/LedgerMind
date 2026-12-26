-- Custom workspace roles and API keys: the two sources of capabilities beside
-- the built-in roles. `resolve.rs` reads both with the membership.
--
-- Kept word for word in the global catalogue migration 000038 (a unit test
-- compares them) and applied by test setups through `ddl::CATALOG_DDL`.
-- Every statement can run again.

CREATE TABLE IF NOT EXISTS global_catalog.workspace_roles (
    id           UUID PRIMARY KEY,
    tenant_id    UUID NOT NULL REFERENCES global_catalog.tenants (id),
    name         VARCHAR(60) NOT NULL,
    description  VARCHAR(200),
    capabilities TEXT[] NOT NULL,
    -- Tax work and Copilot, which have a scope and no capability.
    extra_scopes TEXT[] NOT NULL DEFAULT '{}',
    status       VARCHAR(16) NOT NULL DEFAULT 'ACTIVE'
                 CHECK (status IN ('ACTIVE', 'ARCHIVED')),
    version      INTEGER NOT NULL DEFAULT 1,
    created_by   UUID NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX IF NOT EXISTS workspace_roles_name
    ON global_catalog.workspace_roles (tenant_id, lower(name)) WHERE status = 'ACTIVE';

ALTER TABLE global_catalog.entity_memberships
    ADD COLUMN IF NOT EXISTS custom_role_id UUID REFERENCES global_catalog.workspace_roles (id);
-- Code that reads only `role` must see the least a custom role can stand for,
-- and a writer that changes `role` and forgets this column must fail.
ALTER TABLE global_catalog.entity_memberships
    DROP CONSTRAINT IF EXISTS entity_memberships_custom_role_base;
ALTER TABLE global_catalog.entity_memberships
    ADD CONSTRAINT entity_memberships_custom_role_base
    CHECK (custom_role_id IS NULL OR role = 'DATA_ENTRY'::global_catalog.user_role);
CREATE INDEX IF NOT EXISTS entity_memberships_custom_role
    ON global_catalog.entity_memberships (custom_role_id) WHERE custom_role_id IS NOT NULL;

-- `id` is the key's service principal, whose membership it acts through.
CREATE TABLE IF NOT EXISTS global_catalog.api_keys (
    id           UUID PRIMARY KEY REFERENCES global_catalog.service_principals (id)
                 ON DELETE CASCADE,
    tenant_id    UUID NOT NULL REFERENCES global_catalog.tenants (id),
    name         VARCHAR(60) NOT NULL,
    -- The first characters, so an owner can tell keys apart. Never the key.
    prefix       VARCHAR(16) NOT NULL,
    key_hash     CHAR(64) NOT NULL UNIQUE,
    capabilities TEXT[] NOT NULL,
    created_by   UUID NOT NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at   TIMESTAMPTZ NOT NULL,
    last_used_at TIMESTAMPTZ,
    revoked_at   TIMESTAMPTZ,
    revoked_by   UUID
);
CREATE INDEX IF NOT EXISTS api_keys_tenant
    ON global_catalog.api_keys (tenant_id, created_at DESC);
