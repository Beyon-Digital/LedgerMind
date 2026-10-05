-- P08 — outbox/inbox, leased jobs, external-effect substrate (handoff §7).
-- Tenant-schema DDL: names are unqualified on purpose — the tenant migration
-- applier wraps execution in a transaction whose first statement is
-- `SET LOCAL search_path TO "<schema>", public`. Idempotent: enum DO blocks,
-- IF NOT EXISTS everywhere — the module's `ddl::JOBS_TENANT_DDL` and the
-- registered tenant_template revision apply the same bytes.

DO $$ BEGIN
    CREATE TYPE job_state AS ENUM
        ('QUEUED', 'LEASED', 'SUCCEEDED', 'DEAD', 'CANCELLED');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
    CREATE TYPE delivery_state AS ENUM
        ('PENDING', 'CLAIMED', 'DELIVERED', 'DEAD');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
    CREATE TYPE inbox_state AS ENUM
        ('RECEIVED', 'PROCESSING', 'PROCESSED', 'REJECTED', 'DEAD');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
    CREATE TYPE effect_state AS ENUM
        ('PREPARED', 'APPROVED', 'CLAIMED', 'SUBMITTED', 'CONFIRMED',
         'FAILED', 'OUTCOME_UNKNOWN', 'CANCELLED');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- ---------------------------------------------------------------------------
-- Outbox (§7.1): immutable event rows written INSIDE the business transaction;
-- mutable delivery/lease state lives on outbox_deliveries so the event row
-- itself never mutates (the event is the fact; the delivery is the transport).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS outbox_events (
    event_id          UUID PRIMARY KEY,
    -- Caller-stable key per (entity) — event_id is derived from it, so a
    -- replay of the staging call restages the same identity.
    event_key         VARCHAR(200) NOT NULL,
    event_type        VARCHAR(64) NOT NULL,
    contract_version  INT NOT NULL DEFAULT 1,
    -- Originating command receipt / command effect, when produced by one.
    command_id        UUID,
    effect_id         UUID,
    entity_id         UUID NOT NULL,
    aggregate_kind    VARCHAR(64),
    aggregate_id      UUID,
    aggregate_version BIGINT,
    payload           JSONB NOT NULL,
    payload_ref       VARCHAR(256),
    payload_digest    CHAR(64) NOT NULL,
    occurred_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    available_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_outbox_event_key UNIQUE (entity_id, event_key)
);

CREATE INDEX IF NOT EXISTS idx_outbox_events_command
    ON outbox_events (command_id) WHERE command_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_outbox_events_aggregate
    ON outbox_events (aggregate_kind, aggregate_id);

CREATE TABLE IF NOT EXISTS outbox_deliveries (
    delivery_id    UUID PRIMARY KEY,
    event_id       UUID NOT NULL REFERENCES outbox_events (event_id),
    channel        VARCHAR(64) NOT NULL DEFAULT 'default',
    state          delivery_state NOT NULL DEFAULT 'PENDING',
    due_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    lease_owner    VARCHAR(128),
    lease_expiry   TIMESTAMPTZ,
    fencing        BIGINT NOT NULL DEFAULT 0,
    attempts       INT NOT NULL DEFAULT 0,
    max_attempts   INT NOT NULL DEFAULT 8,
    last_error_code   VARCHAR(64),
    last_error_reason TEXT,
    delivered_at   TIMESTAMPTZ,
    delivery_proof JSONB,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_delivery_channel UNIQUE (event_id, channel)
);

-- §7.1: ready rows and expired leases are indexed separately.
CREATE INDEX IF NOT EXISTS idx_deliveries_ready
    ON outbox_deliveries (due_at) WHERE state = 'PENDING';
CREATE INDEX IF NOT EXISTS idx_deliveries_lease
    ON outbox_deliveries (lease_expiry) WHERE state = 'CLAIMED';

-- ---------------------------------------------------------------------------
-- Inbox (§7.1): durable dedupe of consumed connector events. The UNIQUE on
-- (connector_id, external_event_id) is the linearization point; a replay
-- under an existing id returns the stored receipt, and a digest mismatch
-- under an existing id is a security/error case, never an overwrite.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS inbox_messages (
    message_id        UUID PRIMARY KEY,
    connector_id      VARCHAR(64) NOT NULL,
    external_event_id VARCHAR(200) NOT NULL,
    received_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    envelope_hash     CHAR(64) NOT NULL,
    payload           JSONB,
    payload_ref       VARCHAR(256),
    state             inbox_state NOT NULL DEFAULT 'RECEIVED',
    handler           VARCHAR(64),
    entity_id         UUID,
    due_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    lease_owner       VARCHAR(128),
    lease_expiry      TIMESTAMPTZ,
    fencing           BIGINT NOT NULL DEFAULT 0,
    attempts          INT NOT NULL DEFAULT 0,
    max_attempts      INT NOT NULL DEFAULT 8,
    last_error_code   VARCHAR(64),
    last_error_reason TEXT,
    receipt           JSONB,
    processed_at      TIMESTAMPTZ,
    correlation_id    VARCHAR(128),
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT unique_inbox_dedupe UNIQUE (connector_id, external_event_id)
);

CREATE INDEX IF NOT EXISTS idx_inbox_ready
    ON inbox_messages (due_at) WHERE state = 'RECEIVED';
CREATE INDEX IF NOT EXISTS idx_inbox_lease
    ON inbox_messages (lease_expiry) WHERE state = 'PROCESSING';

-- ---------------------------------------------------------------------------
-- Jobs (§7.1): typed, versioned, allowlisted handlers; lease + fencing;
-- cancellation request; recorded terminal states.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS jobs (
    job_id          UUID PRIMARY KEY,
    dedupe_key      VARCHAR(200) NOT NULL,
    handler         VARCHAR(64) NOT NULL,
    handler_version INT NOT NULL DEFAULT 1,
    input           JSONB NOT NULL,
    input_digest    CHAR(64) NOT NULL,
    entity_id       UUID NOT NULL,
    book_id         UUID,
    command_id      UUID,
    effect_id       UUID,
    correlation_id  VARCHAR(128),
    causation_id    VARCHAR(128),
    due_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    state           job_state NOT NULL DEFAULT 'QUEUED',
    attempts        INT NOT NULL DEFAULT 0,
    max_attempts    INT NOT NULL DEFAULT 8,
    lease_owner     VARCHAR(128),
    lease_expiry    TIMESTAMPTZ,
    fencing         BIGINT NOT NULL DEFAULT 0,
    cancel_requested BOOLEAN NOT NULL DEFAULT FALSE,
    last_error_code   VARCHAR(64),
    last_error_reason TEXT,
    result          JSONB,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at    TIMESTAMPTZ,
    CONSTRAINT unique_job_dedupe UNIQUE (dedupe_key)
);

CREATE INDEX IF NOT EXISTS idx_jobs_ready
    ON jobs (due_at) WHERE state = 'QUEUED';
CREATE INDEX IF NOT EXISTS idx_jobs_lease
    ON jobs (lease_expiry) WHERE state = 'LEASED';
CREATE INDEX IF NOT EXISTS idx_jobs_entity
    ON jobs (entity_id, state);

-- ---------------------------------------------------------------------------
-- External effects (§7.1/§7.3): outbound effect intents with deterministic
-- identity (execution_key → effect_id), an immutable destination/payload
-- digest pair, and the provider idempotency key sent verbatim on every
-- attempt — never regenerated on recovery.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS external_effects (
    effect_id       UUID PRIMARY KEY,
    execution_key   VARCHAR(200) NOT NULL,
    connector       VARCHAR(64) NOT NULL,
    operation       VARCHAR(64) NOT NULL,
    contract_version INT NOT NULL DEFAULT 1,
    entity_id       UUID NOT NULL,
    command_id      UUID,
    command_effect_id UUID,
    destination_digest CHAR(64) NOT NULL,
    payload_digest  CHAR(64) NOT NULL,
    destination     JSONB,
    payload         JSONB,
    -- Sent to the provider on every attempt; recovery reuses this identity
    -- and never mints a fresh one (§7.2 — no regenerated payment ids).
    provider_idempotency_key VARCHAR(200) NOT NULL,
    provider_ref    VARCHAR(256),
    state           effect_state NOT NULL DEFAULT 'PREPARED',
    -- Adapter-declared: the operation is safely retryable under the same
    -- provider idempotency key (provider dedupes). Non-idempotent rows can
    -- never be blindly re-driven — ambiguity parks for reconciliation.
    idempotent      BOOLEAN NOT NULL DEFAULT FALSE,
    attempts        INT NOT NULL DEFAULT 0,
    max_attempts    INT NOT NULL DEFAULT 3,
    due_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    lease_owner     VARCHAR(128),
    lease_expiry    TIMESTAMPTZ,
    fencing         BIGINT NOT NULL DEFAULT 0,
    cancellation_requested BOOLEAN NOT NULL DEFAULT FALSE,
    cancellation_ref VARCHAR(200),
    approval_ref    VARCHAR(200),
    last_attempt_at TIMESTAMPTZ,
    last_checked_at TIMESTAMPTZ,
    response_evidence JSONB,
    last_error_code   VARCHAR(64),
    last_error_reason TEXT,
    -- NULL | PARKED | RECONCILED — disposition for ambiguous outcomes (§7.3).
    reconciliation  VARCHAR(32),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at    TIMESTAMPTZ,
    CONSTRAINT unique_effect_execution UNIQUE (execution_key),
    CONSTRAINT unique_effect_provider_key
        UNIQUE (connector, provider_idempotency_key)
);

CREATE INDEX IF NOT EXISTS idx_effects_ready
    ON external_effects (due_at) WHERE state = 'APPROVED';
CREATE INDEX IF NOT EXISTS idx_effects_lease
    ON external_effects (lease_expiry) WHERE state IN ('CLAIMED', 'SUBMITTED');

-- ---------------------------------------------------------------------------
-- Dead letters (§7.2): every permanent failure lands here with safe details
-- and retry/reconcile action descriptors — the durable input P10's WorkItem
-- projection consumes. Nothing disappears into logs.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS dead_letters (
    dead_letter_id UUID PRIMARY KEY,
    -- '<kind>:<source_id>' — dedupe-stable so a repeated dead-letter write
    -- for the same source is idempotent.
    dedupe_key     VARCHAR(220) NOT NULL,
    source_kind    VARCHAR(16) NOT NULL,
    source_id      UUID NOT NULL,
    reason_code    VARCHAR(64) NOT NULL,
    safe_detail    JSONB NOT NULL,
    action_hints   JSONB NOT NULL,
    entity_id      UUID,
    recorded_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_at    TIMESTAMPTZ,
    resolution     VARCHAR(32),
    CONSTRAINT unique_dead_letter_dedupe UNIQUE (dedupe_key)
);

CREATE INDEX IF NOT EXISTS idx_dead_letters_open
    ON dead_letters (recorded_at) WHERE resolved_at IS NULL;

-- HC05 — worker fleet heartbeats. One row per (worker, tenant) written
-- through the same tenant-scoped route the claims use, so a fresh beat
-- attests reachability AND substrate compatibility (the write fails when
-- the DDL is absent/drifted); readiness = a recent RUNNING beat at the
-- expected `substrate_epoch`. HTTP health alone is not finance
-- readiness.
CREATE TABLE IF NOT EXISTS worker_heartbeats (
    worker_id       VARCHAR(128) NOT NULL,
    tenant_id       UUID NOT NULL,
    -- The jobs-substrate contract epoch the writer was built against
    -- (jobs::host::WORKER_SCHEMA_EPOCH).
    substrate_epoch INT NOT NULL,
    state           VARCHAR(16) NOT NULL,   -- RUNNING|DRAINING|STOPPED
    started_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_beat_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    pass_count      BIGINT NOT NULL DEFAULT 0,
    diag            JSONB NOT NULL DEFAULT '{}'::jsonb,
    PRIMARY KEY (worker_id, tenant_id)
);

CREATE INDEX IF NOT EXISTS idx_worker_heartbeats_tenant
    ON worker_heartbeats (tenant_id, last_beat_at);
