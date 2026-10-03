-- ============================================================================
-- document-delivery tenant schema objects (C07)
--
-- Render artifacts, delivery intents, and per-attempt evidence for issued-
-- document email delivery (handoff §7.5/§25). Style mirrors the commercial
-- documents DDL: VARCHAR + CHECK over enums, append-only guard triggers,
-- deterministic-row-friendly columns only.
--
-- Requires (same tenant schema): commercial_headers_v2, parties,
-- party_contact_channels, jobs, dead_letters, evidence_objects.
-- ============================================================================

-- ---------------------------------------------------------------------------
-- Guard: render artifacts are insert-only — content-addressed rows never
-- mutate and never delete (the content hash IS the row's meaning).
-- ---------------------------------------------------------------------------
CREATE OR REPLACE FUNCTION delivery_artifact_guard() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:delivery_render_artifacts';
END;
$$ LANGUAGE plpgsql;

-- ---------------------------------------------------------------------------
-- Guard: delivery intents — frozen identity columns, legal state
-- transitions only, write-once stamps, row_version fencing.
-- ---------------------------------------------------------------------------
CREATE OR REPLACE FUNCTION delivery_intent_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:delivery_intents';
    END IF;
    -- Identity columns never move: the intent IS the tuple of
    -- (document, snapshot, channel, party, dedupe key, provider key).
    IF NEW.intent_id IS DISTINCT FROM OLD.intent_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.header_id IS DISTINCT FROM OLD.header_id
       OR NEW.document_kind IS DISTINCT FROM OLD.document_kind
       OR NEW.document_number IS DISTINCT FROM OLD.document_number
       OR NEW.snapshot_digest IS DISTINCT FROM OLD.snapshot_digest
       OR NEW.channel IS DISTINCT FROM OLD.channel
       OR NEW.party_id IS DISTINCT FROM OLD.party_id
       OR NEW.dedupe_key IS DISTINCT FROM OLD.dedupe_key
       OR NEW.provider_message_key IS DISTINCT FROM OLD.provider_message_key
       OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
       OR NEW.created_by_kind IS DISTINCT FROM OLD.created_by_kind
       OR NEW.created_by_id IS DISTINCT FROM OLD.created_by_id THEN
        RAISE EXCEPTION 'frozen_column_violation:delivery_intents';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:delivery_intents';
    END IF;
    -- Resolved recipient is write-once: NULL may become a value
    -- (self-heal after a prepare-time resolution), a value may never
    -- become another — retries must not silently retarget.
    IF OLD.recipient_address IS NOT NULL
       AND NEW.recipient_address IS DISTINCT FROM OLD.recipient_address THEN
        RAISE EXCEPTION 'recipient_mutation_violation:delivery_intents';
    END IF;
    IF OLD.recipient_channel_id IS NOT NULL
       AND NEW.recipient_channel_id IS DISTINCT FROM OLD.recipient_channel_id THEN
        RAISE EXCEPTION 'recipient_mutation_violation:delivery_intents';
    END IF;
    -- The pinned artifact may be set once while QUEUED (self-heal); it
    -- may never change afterwards.
    IF OLD.artifact_id IS NOT NULL
       AND NEW.artifact_id IS DISTINCT FROM OLD.artifact_id THEN
        RAISE EXCEPTION 'artifact_mutation_violation:delivery_intents';
    END IF;
    -- dead_letter_id is write-once.
    IF OLD.dead_letter_id IS NOT NULL
       AND NEW.dead_letter_id IS DISTINCT FROM OLD.dead_letter_id THEN
        RAISE EXCEPTION 'frozen_column_violation:delivery_intents';
    END IF;
    -- Legal transitions: QUEUED -> DELIVERED|DEAD|CANCELLED, and the
    -- requeue path DEAD -> QUEUED which must carry a bumped enqueue
    -- generation. Terminal states otherwise hold.
    IF OLD.status = 'QUEUED' THEN
        IF NEW.status NOT IN ('QUEUED', 'DELIVERED', 'DEAD', 'CANCELLED') THEN
            RAISE EXCEPTION 'status_transition_violation:delivery_intents';
        END IF;
        IF NEW.enqueue_seq <> OLD.enqueue_seq THEN
            RAISE EXCEPTION 'enqueue_seq_violation:delivery_intents';
        END IF;
    ELSIF OLD.status = 'DEAD' THEN
        IF NEW.status NOT IN ('DEAD', 'QUEUED') THEN
            RAISE EXCEPTION 'status_transition_violation:delivery_intents';
        END IF;
        IF NEW.status = 'QUEUED' AND NEW.enqueue_seq <= OLD.enqueue_seq THEN
            RAISE EXCEPTION 'enqueue_seq_violation:delivery_intents';
        END IF;
        IF NEW.status = 'DEAD' AND NEW.enqueue_seq <> OLD.enqueue_seq THEN
            RAISE EXCEPTION 'enqueue_seq_violation:delivery_intents';
        END IF;
    ELSE
        -- DELIVERED / CANCELLED are terminal.
        IF NEW.status <> OLD.status THEN
            RAISE EXCEPTION 'status_transition_violation:delivery_intents';
        END IF;
        IF NEW.enqueue_seq <> OLD.enqueue_seq THEN
            RAISE EXCEPTION 'enqueue_seq_violation:delivery_intents';
        END IF;
    END IF;
    -- delivered_at only appears on the DELIVERED transition and is then
    -- frozen; delivery_receipt likewise.
    IF NEW.delivered_at IS DISTINCT FROM OLD.delivered_at
       AND (OLD.delivered_at IS NOT NULL OR NEW.status <> 'DELIVERED') THEN
        RAISE EXCEPTION 'delivered_stamp_violation:delivery_intents';
    END IF;
    IF NEW.delivery_receipt IS DISTINCT FROM OLD.delivery_receipt
       AND OLD.delivery_receipt IS NOT NULL THEN
        RAISE EXCEPTION 'delivered_stamp_violation:delivery_intents';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

-- ---------------------------------------------------------------------------
-- Guard: attempts are insert-only evidence.
-- ---------------------------------------------------------------------------
CREATE OR REPLACE FUNCTION delivery_attempt_guard() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:delivery_attempts';
END;
$$ LANGUAGE plpgsql;

-- ---------------------------------------------------------------------------
-- delivery_render_artifacts — the content-addressed, PDF-ready render of
-- one issued snapshot under one (template, version, locale).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS delivery_render_artifacts (
    artifact_id      UUID PRIMARY KEY,
    entity_id        UUID NOT NULL,
    header_id        UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    document_kind    VARCHAR(15) NOT NULL,
    document_number  VARCHAR(64) NOT NULL,
    snapshot_digest  CHAR(64) NOT NULL,
    render_template  VARCHAR(120) NOT NULL,
    template_version INTEGER NOT NULL,
    locale           VARCHAR(35) NOT NULL,
    mime_type        VARCHAR(80) NOT NULL,
    -- SHA-256 hex of `body` — the evidence checksum.
    content_hash     CHAR(64) NOT NULL,
    body             TEXT NOT NULL,
    evidence_id      UUID NOT NULL REFERENCES evidence_objects (evidence_id),
    created_command_id UUID,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (document_kind IN ('INVOICE', 'BILL', 'QUOTE', 'CREDIT_NOTE', 'DEBIT_NOTE')),
    CHECK (template_version > 0),
    CONSTRAINT delivery_artifact_content
        UNIQUE (entity_id, render_template, template_version, locale, content_hash)
);
CREATE INDEX IF NOT EXISTS idx_delivery_artifacts_header
    ON delivery_render_artifacts (header_id);

DROP TRIGGER IF EXISTS delivery_render_artifacts_guard ON delivery_render_artifacts;
CREATE TRIGGER delivery_render_artifacts_guard BEFORE UPDATE OR DELETE
    ON delivery_render_artifacts
    FOR EACH ROW EXECUTE FUNCTION delivery_artifact_guard();

-- ---------------------------------------------------------------------------
-- delivery_intents — the durable delivery request: which frozen snapshot,
-- to whom (pinned), through which artifact, and its lifecycle stamp.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS delivery_intents (
    intent_id            UUID PRIMARY KEY,
    entity_id            UUID NOT NULL,
    header_id            UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    document_kind        VARCHAR(15) NOT NULL,
    document_number      VARCHAR(64) NOT NULL,
    snapshot_digest      CHAR(64) NOT NULL,
    channel              VARCHAR(10) NOT NULL,
    party_id             UUID NOT NULL REFERENCES parties (party_id),
    recipient_channel_id UUID REFERENCES party_contact_channels (contact_channel_id),
    -- Write-once at dispatch (or first prepare) — retries never
    -- re-resolve. NULL means "resolve at first prepare" (self-heal).
    recipient_address    VARCHAR(320),
    artifact_id          UUID REFERENCES delivery_render_artifacts (artifact_id),
    status               VARCHAR(10) NOT NULL DEFAULT 'QUEUED',
    -- '(entity_id, dedupe_key)' UNIQUE: one delivery per
    -- (snapshot, channel, purpose, locale).
    dedupe_key           VARCHAR(255) NOT NULL,
    -- Provider-side idempotency key — deterministic per intent.
    provider_message_key VARCHAR(200) NOT NULL,
    -- Generation of the delivery job; dispatch writes 1, each requeue +1.
    enqueue_seq          INTEGER NOT NULL DEFAULT 1,
    attempt_count        BIGINT NOT NULL DEFAULT 0,
    last_error_code      VARCHAR(64),
    last_error_reason    VARCHAR(255),
    delivered_at         TIMESTAMPTZ,
    delivery_receipt     JSONB,
    dead_letter_id       UUID REFERENCES dead_letters (dead_letter_id),
    created_command_id   UUID NOT NULL,
    created_by_kind      VARCHAR(20) NOT NULL,
    created_by_id        VARCHAR(64) NOT NULL,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version          BIGINT NOT NULL DEFAULT 1,
    CHECK (document_kind IN ('INVOICE', 'BILL', 'QUOTE', 'CREDIT_NOTE', 'DEBIT_NOTE')),
    CHECK (channel IN ('EMAIL')),
    CHECK (status IN ('QUEUED', 'DELIVERED', 'DEAD', 'CANCELLED')),
    CHECK (enqueue_seq >= 1),
    CHECK (attempt_count >= 0),
    CHECK (row_version > 0),
    CONSTRAINT delivery_intent_dedupe UNIQUE (entity_id, dedupe_key)
);
CREATE INDEX IF NOT EXISTS idx_delivery_intents_header
    ON delivery_intents (header_id);
CREATE INDEX IF NOT EXISTS idx_delivery_intents_entity_status
    ON delivery_intents (entity_id, status);
CREATE INDEX IF NOT EXISTS idx_delivery_intents_dead_letter
    ON delivery_intents (dead_letter_id) WHERE dead_letter_id IS NOT NULL;

DROP TRIGGER IF EXISTS delivery_intents_guard ON delivery_intents;
CREATE TRIGGER delivery_intents_guard BEFORE UPDATE OR DELETE
    ON delivery_intents
    FOR EACH ROW EXECUTE FUNCTION delivery_intent_guard();

-- ---------------------------------------------------------------------------
-- delivery_attempts — per-attempt evidence: what the adapter was asked,
-- what it answered, classified. Append-only.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS delivery_attempts (
    attempt_id           UUID PRIMARY KEY,
    intent_id            UUID NOT NULL REFERENCES delivery_intents (intent_id),
    entity_id            UUID NOT NULL,
    job_id               UUID NOT NULL REFERENCES jobs (job_id),
    attempt_no           INTEGER NOT NULL,
    artifact_id          UUID REFERENCES delivery_render_artifacts (artifact_id),
    recipient_address    VARCHAR(320),
    provider_message_key VARCHAR(200) NOT NULL,
    outcome              VARCHAR(20) NOT NULL,
    failure_code         VARCHAR(64),
    failure_reason       VARCHAR(255),
    provider_ref         VARCHAR(200),
    -- true when the adapter returned a previously recorded send — the
    -- retry did NOT double-send.
    deduplicated         BOOLEAN NOT NULL DEFAULT FALSE,
    started_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (attempt_no >= 1),
    CHECK (outcome IN ('SENT', 'FAILED_RETRYABLE', 'FAILED_PERMANENT')),
    CONSTRAINT delivery_attempt_dedupe UNIQUE (job_id, attempt_no)
);
CREATE INDEX IF NOT EXISTS idx_delivery_attempts_intent
    ON delivery_attempts (intent_id, attempt_no);

DROP TRIGGER IF EXISTS delivery_attempts_guard ON delivery_attempts;
CREATE TRIGGER delivery_attempts_guard BEFORE UPDATE OR DELETE
    ON delivery_attempts
    FOR EACH ROW EXECUTE FUNCTION delivery_attempt_guard();
