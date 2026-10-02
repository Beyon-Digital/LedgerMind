-- P06 — command kernel tables (tenant side).
--
-- `command_receipts`: one row per (operation, idempotency_key) inside the
-- resolved tenant — the durable, byte-stable record of a command's outcome
-- (handoff §6.3, contracts/v1/command-envelope.md). `command_effects`: the
-- deterministic effect identities a committed command produced, unique per
-- command+ordinal. `command_audit_events`: the append-only audit log for
-- every accepted/rejected command and each replay/recovery observation.
--
-- All statements are idempotent so `ddl.rs`, bootstrap, and the registered
-- migration can all apply this file safely (CREATE TYPE has no IF NOT
-- EXISTS — wrap enum creation in a DO block; tables/indexes use
-- IF NOT EXISTS). Names are intentionally unqualified: the applier scopes
-- the tenant schema through `SET LOCAL search_path`.

DO $$ BEGIN
    CREATE TYPE command_state AS ENUM
        ('RECEIVED', 'SUCCEEDED', 'FAILED', 'DENIED', 'AMBIGUOUS');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
    CREATE TYPE command_outcome AS ENUM
        ('SUCCEEDED', 'FAILED', 'DENIED', 'AMBIGUOUS');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- command_receipts — uniqueness is tenant+operation+key (per-tenant table,
-- so operation+key). `state` is 'RECEIVED' only inside the open UoW
-- transaction; a committed row is always terminal.
CREATE TABLE IF NOT EXISTS command_receipts (
    command_id UUID PRIMARY KEY,
    operation VARCHAR(128) NOT NULL,
    contract_version INT NOT NULL,
    idempotency_key VARCHAR(128) NOT NULL,
    payload_digest CHAR(64) NOT NULL,
    principal_kind VARCHAR(16) NOT NULL,
    principal_id UUID NOT NULL,
    membership_id UUID,
    entity_id UUID NOT NULL,
    book_id UUID,
    claim_id UUID,
    channel VARCHAR(16) NOT NULL,
    state command_state NOT NULL DEFAULT 'RECEIVED',
    result JSONB,
    error_code VARCHAR(64),
    error_reason TEXT,
    business_ids JSONB NOT NULL DEFAULT '[]'::jsonb,
    correlation_id VARCHAR(128),
    causation_id VARCHAR(128),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at TIMESTAMPTZ,
    CONSTRAINT unique_operation_idempotency UNIQUE (operation, idempotency_key)
);
CREATE INDEX IF NOT EXISTS idx_command_receipts_principal
    ON command_receipts(principal_id, created_at);
CREATE INDEX IF NOT EXISTS idx_command_receipts_claim
    ON command_receipts(claim_id) WHERE claim_id IS NOT NULL;

-- command_effects — deterministic identities for the effects a command
-- produced (journal events, receipts). `effect_id` derives from the stable
-- command identity plus the explicit effect key — never fresh randomness,
-- so replay reproduces identical identifiers.
CREATE TABLE IF NOT EXISTS command_effects (
    effect_id UUID PRIMARY KEY,
    command_id UUID NOT NULL REFERENCES command_receipts(command_id),
    ordinal INT NOT NULL,
    effect_kind VARCHAR(64) NOT NULL,
    effect_key VARCHAR(128) NOT NULL,
    target_book_id UUID,
    target VARCHAR(128),
    request_digest CHAR(64) NOT NULL,
    outcome command_outcome NOT NULL,
    result_ref VARCHAR(256),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_command_effect_ordinal UNIQUE (command_id, ordinal),
    CONSTRAINT unique_command_effect_key UNIQUE (command_id, effect_key)
);

-- command_audit_events — append-only audit. `command_id` is nullable and
-- deliberately NOT a foreign key: denied-attempt security rows can persist
-- independently of any receipt (handoff §6.3 — they must never masquerade
-- as a successful financial audit, hence the explicit DENIED outcome and
-- pre-receipt phases).
CREATE TABLE IF NOT EXISTS command_audit_events (
    audit_id UUID PRIMARY KEY,
    command_id UUID,
    phase VARCHAR(32) NOT NULL,
    outcome command_outcome NOT NULL,
    operation VARCHAR(128),
    idempotency_key VARCHAR(128),
    payload_digest CHAR(64),
    principal_kind VARCHAR(16),
    principal_id UUID,
    membership_id UUID,
    entity_id UUID,
    book_id UUID,
    tenant_id UUID,
    channel VARCHAR(16),
    claim_id UUID,
    error_code VARCHAR(64),
    error_reason TEXT,
    state_before_digest CHAR(64),
    state_after_digest CHAR(64),
    correlation_id VARCHAR(128),
    causation_id VARCHAR(128),
    detail JSONB,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_command_audit_entity
    ON command_audit_events(entity_id, recorded_at);
CREATE INDEX IF NOT EXISTS idx_command_audit_command
    ON command_audit_events(command_id) WHERE command_id IS NOT NULL;
