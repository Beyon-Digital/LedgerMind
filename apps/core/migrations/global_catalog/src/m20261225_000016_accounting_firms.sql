-- Accounting firms (ADR-0018, .kiro/specs/accounting-firms).
--
-- A firm sits beside organisations, never inside them. It is attached to a
-- workspace by that workspace's owner, who sets the highest role the firm's
-- people may hold there. Putting a firm's person on a client writes ordinary
-- membership rows marked with the firm (`firm_id` below), so authorization
-- keeps one evaluation point and ending the attachment removes exactly them.
CREATE TABLE IF NOT EXISTS global_catalog.firms (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL CHECK (char_length(btrim(name)) BETWEEN 1 AND 120),
    status TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'CLOSED')),
    created_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS global_catalog.firm_members (
    firm_id UUID NOT NULL REFERENCES global_catalog.firms (id),
    user_id UUID NOT NULL,
    firm_role TEXT NOT NULL CHECK (firm_role IN ('PARTNER', 'MANAGER', 'STAFF')),
    status TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'ENDED')),
    -- The note on the link the person joined through: the only name the firm
    -- can be shown (LedgerMind stores no real email).
    label TEXT CHECK (label IS NULL OR char_length(label) <= 200),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (firm_id, user_id)
);
CREATE INDEX IF NOT EXISTS firm_members_user_idx
    ON global_catalog.firm_members (user_id) WHERE status = 'ACTIVE';

-- Single-use bearer links, hashed like workspace invite links. A MEMBER link
-- adds a person to the firm; a CLIENT link lets a workspace owner attach it.
CREATE TABLE IF NOT EXISTS global_catalog.firm_links (
    id UUID PRIMARY KEY,
    firm_id UUID NOT NULL REFERENCES global_catalog.firms (id),
    kind TEXT NOT NULL CHECK (kind IN ('MEMBER', 'CLIENT')),
    token_hash TEXT NOT NULL UNIQUE CHECK (token_hash ~ '^[0-9a-f]{64}$'),
    firm_role TEXT CHECK (firm_role IN ('PARTNER', 'MANAGER', 'STAFF')),
    note TEXT CHECK (note IS NULL OR char_length(note) <= 200),
    created_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ NOT NULL,
    used_by UUID,
    used_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    CHECK ((kind = 'MEMBER') = (firm_role IS NOT NULL)),
    CHECK ((used_by IS NULL) = (used_at IS NULL)),
    CHECK (expires_at > created_at)
);
CREATE INDEX IF NOT EXISTS firm_links_firm_idx
    ON global_catalog.firm_links (firm_id, created_at DESC);

CREATE TABLE IF NOT EXISTS global_catalog.firm_clients (
    id UUID PRIMARY KEY,
    firm_id UUID NOT NULL REFERENCES global_catalog.firms (id),
    tenant_id UUID NOT NULL REFERENCES global_catalog.tenants (id),
    -- The most a firm's person may be in this workspace. Never the owner.
    highest_role TEXT NOT NULL CHECK (highest_role IN (
        'FINANCE_MANAGER', 'DATA_ENTRY', 'EXTERNAL_AUDITOR', 'CA_PARTNER')),
    status TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'ENDED')),
    attached_by UUID NOT NULL,
    attached_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    ended_by UUID,
    ended_at TIMESTAMPTZ,
    CHECK ((status = 'ENDED') = (ended_at IS NOT NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS firm_clients_one_active
    ON global_catalog.firm_clients (firm_id, tenant_id) WHERE status = 'ACTIVE';
CREATE INDEX IF NOT EXISTS firm_clients_tenant_idx
    ON global_catalog.firm_clients (tenant_id) WHERE status = 'ACTIVE';

-- What a firm sees of a client without opening its books: counts, dates,
-- states and totals only, refreshed by the worker.
CREATE TABLE IF NOT EXISTS global_catalog.firm_client_summary (
    tenant_id UUID PRIMARY KEY REFERENCES global_catalog.tenants (id),
    needs_you INTEGER NOT NULL DEFAULT 0 CHECK (needs_you >= 0),
    bank_lines_to_review INTEGER NOT NULL DEFAULT 0 CHECK (bank_lines_to_review >= 0),
    receivables_overdue_count INTEGER NOT NULL DEFAULT 0 CHECK (receivables_overdue_count >= 0),
    receivables_overdue_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    payables_overdue_count INTEGER NOT NULL DEFAULT 0 CHECK (payables_overdue_count >= 0),
    payables_overdue_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    currency VARCHAR(3),
    close_state TEXT,
    refreshed_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Which firm a membership comes from. NULL is a direct membership.
ALTER TABLE global_catalog.entity_memberships
    ADD COLUMN IF NOT EXISTS firm_id UUID REFERENCES global_catalog.firms (id);
ALTER TABLE global_catalog.tenant_assignments
    ADD COLUMN IF NOT EXISTS firm_id UUID REFERENCES global_catalog.firms (id);
CREATE INDEX IF NOT EXISTS entity_memberships_firm_idx
    ON global_catalog.entity_memberships (firm_id) WHERE firm_id IS NOT NULL;

-- Firm changes are recorded in the transaction that makes them. Append-only.
CREATE TABLE IF NOT EXISTS global_catalog.firm_audit (
    id BIGSERIAL PRIMARY KEY,
    firm_id UUID NOT NULL,
    tenant_id UUID,
    actor_user_id UUID,
    subject_user_id UUID,
    action TEXT NOT NULL CHECK (action IN (
        'FIRM_CREATED', 'LINK_CREATED', 'LINK_REVOKED', 'MEMBER_JOINED',
        'MEMBER_ROLE_CHANGED', 'MEMBER_REMOVED', 'CLIENT_ATTACHED',
        'CLIENT_CEILING_CHANGED', 'CLIENT_ENDED', 'STAFF_ASSIGNED',
        'STAFF_UNASSIGNED')),
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS firm_audit_firm_idx
    ON global_catalog.firm_audit (firm_id, id DESC);
CREATE OR REPLACE FUNCTION global_catalog.reject_firm_audit_mutation()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'firm_audit is append-only'; END; $$;
DROP TRIGGER IF EXISTS firm_audit_append_only ON global_catalog.firm_audit;
CREATE TRIGGER firm_audit_append_only
    BEFORE UPDATE OR DELETE OR TRUNCATE ON global_catalog.firm_audit
    FOR EACH STATEMENT EXECUTE FUNCTION global_catalog.reject_firm_audit_mutation();
