-- E04 — Revenue contracts and bounded recognition profiles tenant
-- schema (handoff §14.4 + §25). Owned tables:
--
--   rev_contracts             — the contract aggregate head; carries the
--                               running billed/recognized position updated
--                               under the head lock inside each execute tx.
--   rev_contract_versions     — immutable accounting terms per version:
--                               transaction price, the reviewed recognition
--                               profile, the posting accounts, and the
--                               modification provenance. A modification
--                               never edits a version — it adds one.
--   rev_obligations           — deliverable units of a version: allocation
--                               basis (allocated_price) plus the bounded
--                               service window the profile spreads over.
--   rev_billing_events        — the explicit billing schedule rows of a
--                               version; PENDING until an authorized
--                               billing command posts them. Billing is an
--                               independent event — it never recognizes.
--   rev_credit_events         — append-only credit memos; each bounded to
--                               the deferred (unearned billed) position at
--                               issue time.
--   rev_recognition_occurrences — the explicit recognition schedule rows
--                               of a version; PENDING until an authorized
--                               recognition command (or its enqueued job)
--                               posts them. UNIQUE anchors occurrence
--                               idempotency; status carries missed/
--                               superseded visibility.
--   rev_contract_events       — append-only contract lifecycle journal.
--
-- Conventions mirror finance/projects: VARCHAR+CHECK vocab, idempotent
-- statements, append-only journals, BEFORE UPDATE guard triggers
-- (write-once origin facts, transition matrices, forward-only
-- row_version). No CREATE INDEX CONCURRENTLY.

-- ---------------------------------------------------------------------
-- rev_contracts — contract head + signed position
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS rev_contracts (
    contract_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID NOT NULL,
    code VARCHAR(64) NOT NULL,
    party_id UUID REFERENCES parties (party_id),
    currency VARCHAR(3) NOT NULL,
    lifecycle VARCHAR(12) NOT NULL DEFAULT 'DRAFT',
    -- Governed by the current ACTIVE version's transaction price; kept on
    -- the head row so the reconciliation position is a single locked read.
    current_version_no INT NOT NULL DEFAULT 0,
    billed_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    recognized_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code),
    CHECK (lifecycle IN ('DRAFT','ACTIVE','COMPLETED','CANCELLED')),
    CHECK (code = btrim(code) AND length(code) > 0),
    CHECK (current_version_no >= 0),
    CHECK (billed_total >= 0),
    CHECK (recognized_total >= 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_rev_contracts_entity
    ON rev_contracts (entity_id, lifecycle);

CREATE TABLE IF NOT EXISTS rev_contract_versions (
    contract_version_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    contract_id UUID NOT NULL REFERENCES rev_contracts (contract_id),
    version_no INT NOT NULL,
    modification_kind VARCHAR(20) NOT NULL,
    -- The bounded first profile — the only compiled-in recognition
    -- policy this era. Unreviewed profiles fail at parse, never silently
    -- mapped (no inferred policy).
    recognition_profile VARCHAR(32) NOT NULL,
    transaction_price NUMERIC(28,4) NOT NULL,
    -- Contract service envelope derived from the obligation windows:
    -- min(service_start) / max(service_end) of the version's obligations.
    service_start DATE NOT NULL,
    service_end DATE NOT NULL,
    -- Modification effective (accounting) date — equals service_start for
    -- the INITIAL version.
    effective_date DATE NOT NULL,
    -- Validated chart accounts (existence + is_active checked at version
    -- creation; the posting bridge re-resolves at execution).
    deferral_account_number VARCHAR(31) NOT NULL,
    revenue_account_number VARCHAR(31) NOT NULL,
    billing_account_number VARCHAR(31) NOT NULL,
    -- Source evidence: bounded provenance refs ({kind,id,version}).
    source_refs JSONB NOT NULL DEFAULT '[]'::jsonb,
    status VARCHAR(12) NOT NULL DEFAULT 'ACTIVE',
    supersedes_version_id UUID,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (contract_id, version_no),
    CHECK (modification_kind IN ('INITIAL','PROSPECTIVE','CUMULATIVE_CATCHUP')),
    CHECK (recognition_profile IN ('STRAIGHT_LINE_MONTHLY')),
    CHECK (transaction_price > 0),
    CHECK (service_end > service_start),
    CHECK (status IN ('ACTIVE','SUPERSEDED')),
    CHECK (version_no > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_rev_versions_contract
    ON rev_contract_versions (contract_id, status);

CREATE TABLE IF NOT EXISTS rev_obligations (
    obligation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    contract_id UUID NOT NULL REFERENCES rev_contracts (contract_id),
    contract_version_id UUID NOT NULL REFERENCES rev_contract_versions (contract_version_id),
    obligation_key VARCHAR(64) NOT NULL,
    description VARCHAR(512) NOT NULL DEFAULT '',
    allocated_price NUMERIC(28,4) NOT NULL,
    -- The share of unrecognized consideration this obligation carries
    -- forward under its version's schedule (allocated for the INITIAL
    -- version; policy-computed for modifications).
    schedule_amount NUMERIC(28,4) NOT NULL,
    service_start DATE NOT NULL,
    service_end DATE NOT NULL,
    status VARCHAR(12) NOT NULL DEFAULT 'ACTIVE',
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (contract_version_id, obligation_key),
    CHECK (allocated_price > 0),
    CHECK (schedule_amount >= 0),
    CHECK (service_end > service_start),
    CHECK (status IN ('ACTIVE','SUPERSEDED')),
    CHECK (obligation_key = btrim(obligation_key) AND length(obligation_key) > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_rev_obligations_contract
    ON rev_obligations (contract_id, status);

CREATE TABLE IF NOT EXISTS rev_billing_events (
    billing_event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    contract_id UUID NOT NULL REFERENCES rev_contracts (contract_id),
    contract_version_id UUID NOT NULL REFERENCES rev_contract_versions (contract_version_id),
    seq INT NOT NULL,
    billing_date DATE NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    status VARCHAR(12) NOT NULL DEFAULT 'PENDING',
    posted_date DATE,
    journal_id UUID,
    -- Optional external document reference (invoice number / evidence id)
    -- recorded as source provenance — the lane stays independent of the
    -- receivables document lifecycle.
    document_ref VARCHAR(255),
    billed_command_id UUID,
    billed_at TIMESTAMPTZ,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (contract_version_id, seq),
    CHECK (amount > 0),
    CHECK (status IN ('PENDING','BILLED','SUPERSEDED','CANCELLED')),
    CHECK (seq > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_rev_billing_due
    ON rev_billing_events (contract_id, status, billing_date);

CREATE TABLE IF NOT EXISTS rev_credit_events (
    credit_event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    contract_id UUID NOT NULL REFERENCES rev_contracts (contract_id),
    contract_version_id UUID NOT NULL REFERENCES rev_contract_versions (contract_version_id),
    credit_date DATE NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    reason VARCHAR(255) NOT NULL DEFAULT '',
    journal_id UUID NOT NULL,
    document_ref VARCHAR(255),
    issued_command_id UUID NOT NULL,
    issued_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (amount > 0)
);
CREATE INDEX IF NOT EXISTS idx_rev_credits_contract
    ON rev_credit_events (contract_id);

CREATE TABLE IF NOT EXISTS rev_recognition_occurrences (
    occurrence_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    contract_id UUID NOT NULL REFERENCES rev_contracts (contract_id),
    contract_version_id UUID NOT NULL REFERENCES rev_contract_versions (contract_version_id),
    -- NULL only for the CATCHUP contract-level adjustment row.
    obligation_id UUID REFERENCES rev_obligations (obligation_id),
    seq INT NOT NULL,
    occurrence_kind VARCHAR(12) NOT NULL,
    period_start DATE NOT NULL,
    period_end DATE NOT NULL,
    recognition_date DATE NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    status VARCHAR(12) NOT NULL DEFAULT 'PENDING',
    posted_date DATE,
    journal_id UUID,
    recognized_command_id UUID,
    recognized_at TIMESTAMPTZ,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (contract_version_id, obligation_id, period_start, occurrence_kind),
    CHECK (occurrence_kind IN ('REGULAR','CATCHUP')),
    CHECK (amount > 0),
    CHECK (status IN ('PENDING','RECOGNIZED','SUPERSEDED','CANCELLED')),
    CHECK (period_end >= period_start),
    CHECK (seq > 0),
    CHECK (row_version > 0)
);
-- One contract-level catch-up row per version (the UNIQUE above cannot
-- anchor NULL obligations).
CREATE UNIQUE INDEX IF NOT EXISTS idx_rev_occurrences_catchup
    ON rev_recognition_occurrences (contract_version_id)
    WHERE occurrence_kind = 'CATCHUP';
CREATE INDEX IF NOT EXISTS idx_rev_occurrences_due
    ON rev_recognition_occurrences (contract_id, status, recognition_date);

CREATE TABLE IF NOT EXISTS rev_contract_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    contract_id UUID NOT NULL REFERENCES rev_contracts (contract_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(16) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (contract_id, seq),
    CHECK (kind IN ('CREATED','ACTIVATED','VERSIONED','BILLED','CREDITED',
                    'RECOGNIZED','COMPLETED','CANCELLED','SCANNED')),
    CHECK (seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_rev_events_contract
    ON rev_contract_events (contract_id, seq);

-- ---------------------------------------------------------------------
-- Guards — write-once origin facts, transition matrices, monotonic
-- row_version; append-only journals.
-- ---------------------------------------------------------------------
CREATE OR REPLACE FUNCTION rev_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'rev journal tables are append-only';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION rev_contract_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'rev_contracts row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.book_id <> OLD.book_id
        OR NEW.code <> OLD.code
        OR NEW.party_id IS DISTINCT FROM OLD.party_id
        OR NEW.currency <> OLD.currency
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'rev_contracts origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'DRAFT' AND NEW.lifecycle IN ('ACTIVE','CANCELLED'))
            OR (OLD.lifecycle = 'ACTIVE' AND NEW.lifecycle IN ('COMPLETED','CANCELLED'))
        ) THEN
            RAISE EXCEPTION 'rev_contracts lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'rev_contracts event_seq is monotonic';
    END IF;
    IF NEW.current_version_no < OLD.current_version_no THEN
        RAISE EXCEPTION 'rev_contracts current_version_no is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS rev_contracts_guard ON rev_contracts;
CREATE TRIGGER rev_contracts_guard BEFORE UPDATE ON rev_contracts
    FOR EACH ROW EXECUTE FUNCTION rev_contract_guard();

CREATE OR REPLACE FUNCTION rev_version_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'rev_contract_versions row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.contract_id <> OLD.contract_id
        OR NEW.version_no <> OLD.version_no
        OR NEW.modification_kind <> OLD.modification_kind
        OR NEW.recognition_profile <> OLD.recognition_profile
        OR NEW.transaction_price <> OLD.transaction_price
        OR NEW.service_start <> OLD.service_start
        OR NEW.service_end <> OLD.service_end
        OR NEW.effective_date <> OLD.effective_date
        OR NEW.deferral_account_number <> OLD.deferral_account_number
        OR NEW.revenue_account_number <> OLD.revenue_account_number
        OR NEW.billing_account_number <> OLD.billing_account_number
        OR NEW.source_refs <> OLD.source_refs
        OR NEW.supersedes_version_id IS DISTINCT FROM OLD.supersedes_version_id
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'rev_contract_versions terms are write-once';
    END IF;
    IF NEW.status <> OLD.status
        AND NOT (OLD.status = 'ACTIVE' AND NEW.status = 'SUPERSEDED') THEN
        RAISE EXCEPTION 'rev_contract_versions status transition % -> % is not permitted',
            OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS rev_versions_guard ON rev_contract_versions;
CREATE TRIGGER rev_versions_guard BEFORE UPDATE ON rev_contract_versions
    FOR EACH ROW EXECUTE FUNCTION rev_version_guard();

CREATE OR REPLACE FUNCTION rev_obligation_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'rev_obligations row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.contract_id <> OLD.contract_id
        OR NEW.contract_version_id <> OLD.contract_version_id
        OR NEW.obligation_key <> OLD.obligation_key
        OR NEW.description <> OLD.description
        OR NEW.allocated_price <> OLD.allocated_price
        OR NEW.schedule_amount <> OLD.schedule_amount
        OR NEW.service_start <> OLD.service_start
        OR NEW.service_end <> OLD.service_end
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'rev_obligations terms are write-once';
    END IF;
    IF NEW.status <> OLD.status
        AND NOT (OLD.status = 'ACTIVE' AND NEW.status = 'SUPERSEDED') THEN
        RAISE EXCEPTION 'rev_obligations status transition % -> % is not permitted',
            OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS rev_obligations_guard ON rev_obligations;
CREATE TRIGGER rev_obligations_guard BEFORE UPDATE ON rev_obligations
    FOR EACH ROW EXECUTE FUNCTION rev_obligation_guard();

CREATE OR REPLACE FUNCTION rev_billing_event_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'rev_billing_events row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.contract_id <> OLD.contract_id
        OR NEW.contract_version_id <> OLD.contract_version_id
        OR NEW.seq <> OLD.seq
        OR NEW.billing_date <> OLD.billing_date
        OR NEW.amount <> OLD.amount
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'rev_billing_events schedule facts are write-once';
    END IF;
    IF NEW.status <> OLD.status THEN
        IF NOT (OLD.status = 'PENDING'
                AND NEW.status IN ('BILLED','SUPERSEDED','CANCELLED')) THEN
            RAISE EXCEPTION 'rev_billing_events status transition % -> % is not permitted',
                OLD.status, NEW.status;
        END IF;
    END IF;
    IF NEW.status = 'BILLED'
        AND (NEW.journal_id IS NULL OR NEW.posted_date IS NULL
             OR NEW.billed_command_id IS NULL OR NEW.billed_at IS NULL) THEN
        RAISE EXCEPTION 'rev_billing_events BILLED requires journal/posted facts';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS rev_billing_guard ON rev_billing_events;
CREATE TRIGGER rev_billing_guard BEFORE UPDATE ON rev_billing_events
    FOR EACH ROW EXECUTE FUNCTION rev_billing_event_guard();

CREATE OR REPLACE FUNCTION rev_occurrence_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'rev_recognition_occurrences row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.contract_id <> OLD.contract_id
        OR NEW.contract_version_id <> OLD.contract_version_id
        OR NEW.obligation_id IS DISTINCT FROM OLD.obligation_id
        OR NEW.seq <> OLD.seq
        OR NEW.occurrence_kind <> OLD.occurrence_kind
        OR NEW.period_start <> OLD.period_start
        OR NEW.period_end <> OLD.period_end
        OR NEW.recognition_date <> OLD.recognition_date
        OR NEW.amount <> OLD.amount
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'rev_recognition_occurrences schedule facts are write-once';
    END IF;
    IF NEW.status <> OLD.status THEN
        IF NOT (OLD.status = 'PENDING'
                AND NEW.status IN ('RECOGNIZED','SUPERSEDED','CANCELLED')) THEN
            RAISE EXCEPTION 'rev_recognition_occurrences status transition % -> % is not permitted',
                OLD.status, NEW.status;
        END IF;
    END IF;
    IF NEW.status = 'RECOGNIZED'
        AND (NEW.journal_id IS NULL OR NEW.posted_date IS NULL
             OR NEW.recognized_command_id IS NULL OR NEW.recognized_at IS NULL) THEN
        RAISE EXCEPTION 'rev_recognition_occurrences RECOGNIZED requires journal/posted facts';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS rev_occurrences_guard ON rev_recognition_occurrences;
CREATE TRIGGER rev_occurrences_guard BEFORE UPDATE ON rev_recognition_occurrences
    FOR EACH ROW EXECUTE FUNCTION rev_occurrence_guard();

DROP TRIGGER IF EXISTS rev_contract_events_append ON rev_contract_events;
CREATE TRIGGER rev_contract_events_append BEFORE UPDATE OR DELETE ON rev_contract_events
    FOR EACH ROW EXECUTE FUNCTION rev_append_only();

DROP TRIGGER IF EXISTS rev_credit_events_append ON rev_credit_events;
CREATE TRIGGER rev_credit_events_append BEFORE UPDATE OR DELETE ON rev_credit_events
    FOR EACH ROW EXECUTE FUNCTION rev_append_only();
