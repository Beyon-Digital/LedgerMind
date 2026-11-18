-- Copy-link workspace invitations (usable-core decision 3).
--
-- `workspace_invitations` is keyed to an invitee's auth-service identity, which
-- an owner does not know in advance (LedgerMind never stores real emails). An
-- invite LINK is a bearer token instead: whoever signs in and presents it once,
-- before it expires, joins the workspace with the stored role and scopes.
--
-- Only a SHA-256 of the token is stored; the token is shown once at creation.
-- A link is single-use, short-lived and revocable. A new table keeps the
-- existing invitation table (and its frozen schema fixtures) unchanged.
CREATE TABLE IF NOT EXISTS global_catalog.workspace_invite_links (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES global_catalog.tenants(id),
    token_hash TEXT NOT NULL UNIQUE CHECK (token_hash ~ '^[0-9a-f]{64}$'),
    assigned_role TEXT NOT NULL CHECK (assigned_role IN (
        'COMPANY_OWNER', 'FINANCE_MANAGER', 'DATA_ENTRY', 'EXTERNAL_AUDITOR', 'CA_PARTNER')),
    granted_scopes TEXT[] NOT NULL DEFAULT '{}',
    note TEXT CHECK (note IS NULL OR char_length(note) <= 200),
    created_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ NOT NULL,
    accepted_by UUID,
    accepted_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    CHECK ((accepted_by IS NULL) = (accepted_at IS NULL)),
    CHECK (expires_at > created_at)
);
CREATE INDEX IF NOT EXISTS workspace_invite_links_tenant_idx
    ON global_catalog.workspace_invite_links (tenant_id, created_at DESC);

-- Membership changes have no audit trail in the catalog (the membership
-- library writes none), so invitation and access changes are recorded here,
-- in the same transaction as the change. Append-only.
CREATE TABLE IF NOT EXISTS global_catalog.membership_audit (
    id BIGSERIAL PRIMARY KEY,
    tenant_id UUID NOT NULL,
    actor_user_id UUID,
    subject_user_id UUID,
    action TEXT NOT NULL CHECK (action IN (
        'INVITE_CREATED', 'INVITE_REVOKED', 'INVITE_ACCEPTED',
        'MEMBER_ROLE_CHANGED', 'MEMBER_ENDED')),
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS membership_audit_tenant_idx
    ON global_catalog.membership_audit (tenant_id, id DESC);
CREATE OR REPLACE FUNCTION global_catalog.reject_membership_audit_mutation()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'membership_audit is append-only'; END; $$;
DROP TRIGGER IF EXISTS membership_audit_append_only ON global_catalog.membership_audit;
CREATE TRIGGER membership_audit_append_only
    BEFORE UPDATE OR DELETE OR TRUNCATE ON global_catalog.membership_audit
    FOR EACH STATEMENT EXECUTE FUNCTION global_catalog.reject_membership_audit_mutation();
