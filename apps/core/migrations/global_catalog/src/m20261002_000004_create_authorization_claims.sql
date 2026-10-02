-- P05 catalog expansion: `authorization_claims` — the short-lived,
-- single-operation claims that bind catalog authority to one pending command
-- (handoff §19.1, contracts/v1/authorization-claims.md).
--
-- A claim row pins the membership row + authorization_version it was minted
-- under. Revocation linearizes on the `entity_memberships` row lock: any
-- authority-affecting write (status change or authorization_version bump)
-- serializes with mint/accept transactions that take the same row
-- FOR UPDATE. A claim is NEVER a reusable bearer permission — one accepted
-- command consumes it; expiry bounds its lifetime.
--
-- `book_id` references the tenant-local `books` row — catalog and tenant
-- are separate databases (ADR-0007), so the reference is documented, not a
-- declared FK; ownership is verified inside the tenant transaction.

DO $$
BEGIN
    CREATE TYPE global_catalog.authorization_claim_state AS ENUM (
        'ISSUED', 'ACCEPTED', 'EXPIRED', 'REVOKED');
EXCEPTION
    WHEN duplicate_object THEN NULL;
END
$$;

CREATE TABLE IF NOT EXISTS global_catalog.authorization_claims (
    id UUID PRIMARY KEY,
    -- 'USER' | 'SERVICE_PRINCIPAL' — mirrors entity_memberships' subject
    -- columns without an enum dependency on user_role.
    principal_kind VARCHAR(24) NOT NULL
        CHECK (principal_kind IN ('USER', 'SERVICE_PRINCIPAL')),
    principal_id UUID NOT NULL,
    entity_id UUID NOT NULL
        REFERENCES global_catalog.legal_entity_directory(entity_id),
    tenant_id UUID NOT NULL REFERENCES global_catalog.tenants(id),
    membership_id UUID NOT NULL
        REFERENCES global_catalog.entity_memberships(id),
    -- Tenant-local books row (no cross-DB FK).
    book_id UUID,
    action VARCHAR(128) NOT NULL,
    -- 64-hex digest of the canonical command payload the claim authorizes.
    payload_digest VARCHAR(64) NOT NULL,
    -- entity_memberships.authorization_version pinned at mint.
    authorization_version INTEGER NOT NULL,
    state global_catalog.authorization_claim_state NOT NULL DEFAULT 'ISSUED',
    channel VARCHAR(24) NOT NULL
        CHECK (channel IN ('REST', 'GRAPHQL', 'LOCAL', 'MCP', 'WORKER')),
    correlation_id VARCHAR(128),
    -- When the command identity is known at mint it is bound immutably;
    -- otherwise the first acceptance binds it.
    bound_command_id UUID,
    issued_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ NOT NULL,
    accepted_at TIMESTAMPTZ,
    accepted_command_id UUID,
    version INTEGER NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS authorization_claims_entity
    ON global_catalog.authorization_claims (entity_id);
CREATE INDEX IF NOT EXISTS authorization_claims_membership
    ON global_catalog.authorization_claims (membership_id);
-- Outstanding-claim bound lookups (mint cap reads these).
CREATE INDEX IF NOT EXISTS authorization_claims_outstanding
    ON global_catalog.authorization_claims (principal_id, entity_id)
    WHERE state = 'ISSUED';
