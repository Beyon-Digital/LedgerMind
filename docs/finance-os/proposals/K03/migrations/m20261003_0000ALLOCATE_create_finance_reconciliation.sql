-- K03 — reconciliation service schema (handoff §12.4): sessions, session
-- line membership, match lifecycle records, and non-duplicating
-- adjustments. Applied inside a tenant schema (search_path is set by the
-- migrator). Idempotent: CREATE OR REPLACE / IF NOT EXISTS throughout.
--
-- Invariants enforced by triggers (never left to application discipline):
--   recon_sessions        — row_version +1; entity/account/book/window and
--                           asserted balances frozen at open; status edges
--                           OPEN→CLOSED and CLOSED→STALE only; close fields
--                           write-once; staleness stamps write-once.
--   recon_session_lines   — membership frozen (session↔line binding is a
--                           snapshot fact); resolution transitions PENDING→
--                           COMMITTED|IGNORED|PARKED|ADJUSTED, and
--                           COMMITTED→PENDING only (match reversal frees
--                           the line for re-reconciliation).
--   recon_matches         — candidate content (rule/policy/allocations/
--                           difference) frozen at proposal; state machine
--                           PROPOSED→CONFIRMED→COMMITTED, PROPOSED|CONFIRMED→
--                           REJECTED, PROPOSED|CONFIRMED→SUPERSEDED,
--                           COMMITTED→REVERSED; produced/linked stamps and
--                           lifecycle audit fields write-once.
--   recon_match_lines     — append-only left membership (no UPDATE/DELETE).
--   recon_session_events  — append-only audit spine (no UPDATE/DELETE).
--   recon_match_events    — append-only audit spine (no UPDATE/DELETE).
--   recon_adjustments     — journal/approval stamps write-once; identity
--                           (entity/line/classification/account/amount)
--                           frozen at insert.
--
-- Staleness (handoff §12.4): `recon_stale_on_bank_line` AFTER INSERT on
-- bank_statement_lines — a statement line committed inside a CLOSED
-- session's window marks that session STALE and appends a STALE_MARKED
-- event; a green conclusion is never silently kept.

-- ---------------------------------------------------------------------------
-- Guard functions
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION recon_session_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:recon_sessions';
    END IF;
    IF NEW.session_id IS DISTINCT FROM OLD.session_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.bank_account_id IS DISTINCT FROM OLD.bank_account_id
       OR NEW.book_id IS DISTINCT FROM OLD.book_id
       OR NEW.window_start IS DISTINCT FROM OLD.window_start
       OR NEW.window_end IS DISTINCT FROM OLD.window_end
       OR NEW.opening_balance IS DISTINCT FROM OLD.opening_balance
       OR NEW.closing_balance IS DISTINCT FROM OLD.closing_balance
       OR NEW.currency IS DISTINCT FROM OLD.currency
       OR NEW.statement_reference IS DISTINCT FROM OLD.statement_reference
       OR NEW.opened_command_id IS DISTINCT FROM OLD.opened_command_id
       OR NEW.opened_by_kind IS DISTINCT FROM OLD.opened_by_kind
       OR NEW.opened_by_id IS DISTINCT FROM OLD.opened_by_id
       OR NEW.opened_at IS DISTINCT FROM OLD.opened_at THEN
        RAISE EXCEPTION 'frozen_column_violation:recon_sessions';
    END IF;
    -- Close fields write once, only while CLOSED.
    IF OLD.status <> 'OPEN' AND NEW.closed_at IS DISTINCT FROM OLD.closed_at THEN
        RAISE EXCEPTION 'recon_sessions_close_rewrite';
    END IF;
    IF OLD.closed_at IS NOT NULL AND (
        NEW.closed_command_id IS DISTINCT FROM OLD.closed_command_id
        OR NEW.closed_by_kind IS DISTINCT FROM OLD.closed_by_kind
        OR NEW.closed_by_id IS DISTINCT FROM OLD.closed_by_id
        OR NEW.conclusion IS DISTINCT FROM OLD.conclusion) THEN
        RAISE EXCEPTION 'recon_sessions_conclusion_rewrite';
    END IF;
    -- Stale stamps write once.
    IF OLD.stale_at IS NOT NULL AND (
        NEW.stale_at IS DISTINCT FROM OLD.stale_at
        OR NEW.staled_line_id IS DISTINCT FROM OLD.staled_line_id) THEN
        RAISE EXCEPTION 'recon_sessions_stale_rewrite';
    END IF;
    IF NEW.status IS DISTINCT FROM OLD.status AND NOT (
        (OLD.status = 'OPEN' AND NEW.status = 'CLOSED')
        OR (OLD.status = 'CLOSED' AND NEW.status = 'STALE')) THEN
        RAISE EXCEPTION 'recon_sessions_status_edge:%->%', OLD.status, NEW.status;
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:recon_sessions';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION recon_session_line_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:recon_session_lines';
    END IF;
    IF NEW.session_id IS DISTINCT FROM OLD.session_id
       OR NEW.bank_line_id IS DISTINCT FROM OLD.bank_line_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.amount IS DISTINCT FROM OLD.amount
       OR NEW.direction IS DISTINCT FROM OLD.direction
       OR NEW.currency IS DISTINCT FROM OLD.currency
       OR NEW.booking_date IS DISTINCT FROM OLD.booking_date THEN
        RAISE EXCEPTION 'frozen_column_violation:recon_session_lines';
    END IF;
    -- match/adjustment/work-item links write once (cleared only by a
    -- committed-match reversal, which also returns resolution to PENDING).
    IF OLD.resolution = 'COMMITTED' AND NEW.resolution = 'PENDING' THEN
        -- reversal edge: links may clear with the reversal
        NULL;
    ELSIF OLD.match_id IS NOT NULL AND NEW.match_id IS DISTINCT FROM OLD.match_id THEN
        RAISE EXCEPTION 'recon_session_lines_match_rewrite';
    ELSIF OLD.adjustment_id IS NOT NULL AND NEW.adjustment_id IS DISTINCT FROM OLD.adjustment_id THEN
        RAISE EXCEPTION 'recon_session_lines_adjustment_rewrite';
    END IF;
    IF NEW.resolution IS DISTINCT FROM OLD.resolution AND NOT (
        (OLD.resolution = 'PENDING'
         AND NEW.resolution IN ('COMMITTED','IGNORED','PARKED','ADJUSTED'))
        OR (OLD.resolution = 'COMMITTED' AND NEW.resolution = 'PENDING')) THEN
        RAISE EXCEPTION 'recon_session_lines_resolution_edge:%->%', OLD.resolution, NEW.resolution;
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:recon_session_lines';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION recon_match_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:recon_matches';
    END IF;
    -- The proposal content is a fact: rule, policy identity, allocations
    -- and difference never move after proposal (a drifted subject fails
    -- validation at commit — it never rewrites the proposal).
    IF NEW.match_id IS DISTINCT FROM OLD.match_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.session_id IS DISTINCT FROM OLD.session_id
       OR NEW.candidate_id IS DISTINCT FROM OLD.candidate_id
       OR NEW.rule IS DISTINCT FROM OLD.rule
       OR NEW.policy_id IS DISTINCT FROM OLD.policy_id
       OR NEW.policy_version IS DISTINCT FROM OLD.policy_version
       OR NEW.policy IS DISTINCT FROM OLD.policy
       OR NEW.allocations IS DISTINCT FROM OLD.allocations
       OR NEW.difference IS DISTINCT FROM OLD.difference
       OR NEW.generated_command_id IS DISTINCT FROM OLD.generated_command_id
       OR NEW.generated_by_kind IS DISTINCT FROM OLD.generated_by_kind
       OR NEW.generated_by_id IS DISTINCT FROM OLD.generated_by_id
       OR NEW.generated_at IS DISTINCT FROM OLD.generated_at THEN
        RAISE EXCEPTION 'frozen_column_violation:recon_matches';
    END IF;
    -- Lifecycle audit stamps write once.
    IF OLD.confirmed_at IS NOT NULL AND NEW.confirmed_at IS DISTINCT FROM OLD.confirmed_at THEN
        RAISE EXCEPTION 'recon_matches_confirm_rewrite';
    END IF;
    IF OLD.committed_at IS NOT NULL AND (
        NEW.committed_at IS DISTINCT FROM OLD.committed_at
        OR NEW.committed_command_id IS DISTINCT FROM OLD.committed_command_id
        OR NEW.committed_by_kind IS DISTINCT FROM OLD.committed_by_kind
        OR NEW.committed_by_id IS DISTINCT FROM OLD.committed_by_id
        OR NEW.produced IS DISTINCT FROM OLD.produced
        OR NEW.linked_payment_id IS DISTINCT FROM OLD.linked_payment_id) THEN
        RAISE EXCEPTION 'recon_matches_commit_rewrite';
    END IF;
    IF OLD.rejected_at IS NOT NULL AND NEW.rejected_at IS DISTINCT FROM OLD.rejected_at THEN
        RAISE EXCEPTION 'recon_matches_reject_rewrite';
    END IF;
    IF OLD.reversed_at IS NOT NULL AND (
        NEW.reversed_at IS DISTINCT FROM OLD.reversed_at
        OR NEW.reversed_command_id IS DISTINCT FROM OLD.reversed_command_id) THEN
        RAISE EXCEPTION 'recon_matches_reverse_rewrite';
    END IF;
    IF NEW.state IS DISTINCT FROM OLD.state AND NOT (
        (OLD.state = 'PROPOSED' AND NEW.state IN ('CONFIRMED','REJECTED','SUPERSEDED'))
        OR (OLD.state = 'CONFIRMED' AND NEW.state IN ('COMMITTED','REJECTED','SUPERSEDED'))
        OR (OLD.state = 'COMMITTED' AND NEW.state = 'REVERSED')) THEN
        RAISE EXCEPTION 'recon_matches_state_edge:%->%', OLD.state, NEW.state;
    END IF;
    -- produced/linked stamps only land on the commit edge.
    IF NEW.state <> 'COMMITTED' AND OLD.state <> 'COMMITTED' THEN
        IF NEW.produced IS DISTINCT FROM OLD.produced
           OR NEW.linked_payment_id IS DISTINCT FROM OLD.linked_payment_id THEN
            RAISE EXCEPTION 'recon_matches_produced_requires_commit';
        END IF;
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:recon_matches';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION recon_adjustment_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:recon_adjustments';
    END IF;
    IF NEW.adjustment_id IS DISTINCT FROM OLD.adjustment_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.session_id IS DISTINCT FROM OLD.session_id
       OR NEW.bank_line_id IS DISTINCT FROM OLD.bank_line_id
       OR NEW.book_id IS DISTINCT FROM OLD.book_id
       OR NEW.classification IS DISTINCT FROM OLD.classification
       OR NEW.counterpart_account_id IS DISTINCT FROM OLD.counterpart_account_id
       OR NEW.counterpart_account_number IS DISTINCT FROM OLD.counterpart_account_number
       OR NEW.amount IS DISTINCT FROM OLD.amount
       OR NEW.currency IS DISTINCT FROM OLD.currency
       OR NEW.direction IS DISTINCT FROM OLD.direction
       OR NEW.accounting_date IS DISTINCT FROM OLD.accounting_date
       OR NEW.reason IS DISTINCT FROM OLD.reason
       OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
       OR NEW.created_by_kind IS DISTINCT FROM OLD.created_by_kind
       OR NEW.created_by_id IS DISTINCT FROM OLD.created_by_id THEN
        RAISE EXCEPTION 'frozen_column_violation:recon_adjustments';
    END IF;
    IF OLD.journal_id IS NOT NULL AND (
        NEW.journal_id IS DISTINCT FROM OLD.journal_id
        OR NEW.journal_number IS DISTINCT FROM OLD.journal_number) THEN
        RAISE EXCEPTION 'recon_adjustments_journal_rewrite';
    END IF;
    IF OLD.approval_id IS NOT NULL AND NEW.approval_id IS DISTINCT FROM OLD.approval_id THEN
        RAISE EXCEPTION 'recon_adjustments_approval_rewrite';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:recon_adjustments';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION recon_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END
$$ LANGUAGE plpgsql;

-- ---------------------------------------------------------------------------
-- Sessions — one open session per bank account; window + balance
-- assertions frozen at open; conclusion recorded at close.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS recon_sessions (
    session_id          UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    bank_account_id     UUID NOT NULL REFERENCES bank_accounts (bank_account_id),
    book_id             UUID NOT NULL REFERENCES books (id),
    -- The statement window in booking dates, inclusive.
    window_start        DATE NOT NULL,
    window_end          DATE NOT NULL,
    -- Asserted statement balances in account currency — the close-out tie.
    opening_balance     NUMERIC(28,4) NOT NULL,
    closing_balance     NUMERIC(28,4) NOT NULL,
    currency            CHAR(3) NOT NULL,
    statement_reference VARCHAR(255),
    status              VARCHAR(8) NOT NULL DEFAULT 'OPEN',
    -- Resumable progress: membership counters + the checkpoint object every
    -- mutating command advances.
    lines_total         BIGINT NOT NULL DEFAULT 0,
    lines_resolved      BIGINT NOT NULL DEFAULT 0,
    checkpoint          JSONB NOT NULL DEFAULT '{}'::jsonb,
    checkpoint_seq      BIGINT NOT NULL DEFAULT 0,
    -- The close-out conclusion: computed totals + the tie — a fact,
    -- write-once.
    conclusion          JSONB,
    opened_command_id   UUID NOT NULL,
    opened_by_kind      VARCHAR(24) NOT NULL,
    opened_by_id        UUID NOT NULL,
    opened_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    closed_command_id   UUID,
    closed_by_kind      VARCHAR(24),
    closed_by_id        UUID,
    closed_at           TIMESTAMPTZ,
    staled_line_id      UUID,
    stale_at            TIMESTAMPTZ,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    CHECK (window_start <= window_end),
    CHECK (status IN ('OPEN','CLOSED','STALE')),
    CHECK (lines_total >= 0 AND lines_resolved >= 0 AND lines_resolved <= lines_total),
    CHECK (checkpoint_seq >= 0),
    CHECK (row_version > 0)
);
-- The deterministic conflict surface: at most one OPEN session per
-- (entity, bank account). A second open races the unique index — the loser
-- is a typed conflict, never a silent second session.
CREATE UNIQUE INDEX IF NOT EXISTS recon_sessions_one_open
    ON recon_sessions (entity_id, bank_account_id) WHERE status = 'OPEN';
CREATE INDEX IF NOT EXISTS idx_recon_sessions_account
    ON recon_sessions (entity_id, bank_account_id, window_start, window_end);
CREATE INDEX IF NOT EXISTS idx_recon_sessions_status
    ON recon_sessions (entity_id, status);

DROP TRIGGER IF EXISTS recon_sessions_guard ON recon_sessions;
CREATE TRIGGER recon_sessions_guard BEFORE UPDATE OR DELETE ON recon_sessions
    FOR EACH ROW EXECUTE FUNCTION recon_session_guard();

-- ---------------------------------------------------------------------------
-- Session line membership — the snapshot of in-window committed bank lines
-- plus per-session resolution state.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS recon_session_lines (
    session_id          UUID NOT NULL REFERENCES recon_sessions (session_id),
    bank_line_id        UUID NOT NULL REFERENCES bank_statement_lines (bank_line_id),
    entity_id           UUID NOT NULL,
    -- Snapshot of the line at attach time (frozen columns — the audit
    -- reads them without re-joining live rows).
    amount              NUMERIC(28,4) NOT NULL,
    direction           VARCHAR(8) NOT NULL,
    currency            CHAR(3) NOT NULL,
    booking_date        DATE NOT NULL,
    resolution          VARCHAR(10) NOT NULL DEFAULT 'PENDING',
    match_id            UUID,
    adjustment_id       UUID,
    work_item_id        UUID,
    resolution_reason   VARCHAR(255),
    resolved_command_id UUID,
    resolved_at         TIMESTAMPTZ,
    attached_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    PRIMARY KEY (session_id, bank_line_id),
    CHECK (direction IN ('DEBIT','CREDIT')),
    CHECK (resolution IN ('PENDING','COMMITTED','IGNORED','PARKED','ADJUSTED')),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_recon_session_lines_pending
    ON recon_session_lines (session_id) WHERE resolution = 'PENDING';
CREATE INDEX IF NOT EXISTS idx_recon_session_lines_line
    ON recon_session_lines (bank_line_id);

DROP TRIGGER IF EXISTS recon_session_lines_guard ON recon_session_lines;
CREATE TRIGGER recon_session_lines_guard BEFORE UPDATE OR DELETE ON recon_session_lines
    FOR EACH ROW EXECUTE FUNCTION recon_session_line_guard();

-- ---------------------------------------------------------------------------
-- Matches — the proposed→confirmed→committed lifecycle record.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS recon_matches (
    match_id            UUID PRIMARY KEY,
    entity_id           UUID NOT NULL,
    session_id          UUID NOT NULL REFERENCES recon_sessions (session_id),
    -- The engine's content-derived candidate id — dedupe claim per
    -- session: regenerating the identical proposal is a no-op.
    candidate_id        CHAR(64) NOT NULL,
    rule                VARCHAR(24) NOT NULL,
    policy_id           VARCHAR(64) NOT NULL,
    policy_version      VARCHAR(64) NOT NULL,
    -- The policy object the proposal bound (bounds + enabled rules) —
    -- commit reconstructs validation under it, never under a later
    -- revision.
    policy              JSONB NOT NULL,
    allocations         JSONB NOT NULL,
    difference          NUMERIC(28,4) NOT NULL,
    state               VARCHAR(10) NOT NULL DEFAULT 'PROPOSED',
    -- What the commit produced: {"payments":[{payment_id, settlement_id,
    -- journal_id, deduplicated}], "allocations":[uuid...]} — write-once
    -- under the guard.
    produced            JSONB,
    -- Link-match target: the already-posted payment this bank line is
    -- bound to (1:1 — the partial unique index below holds the claim).
    linked_payment_id   UUID,
    generated_command_id UUID NOT NULL,
    generated_by_kind   VARCHAR(24) NOT NULL,
    generated_by_id     UUID NOT NULL,
    generated_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    confirmed_command_id UUID,
    confirmed_by_kind   VARCHAR(24),
    confirmed_by_id     UUID,
    confirmed_at        TIMESTAMPTZ,
    committed_command_id UUID,
    committed_by_kind   VARCHAR(24),
    committed_by_id     UUID,
    committed_at        TIMESTAMPTZ,
    rejected_command_id UUID,
    rejected_by_kind    VARCHAR(24),
    rejected_by_id      UUID,
    rejected_at         TIMESTAMPTZ,
    rejection_reason    VARCHAR(255),
    reversed_command_id UUID,
    reversed_by_kind    VARCHAR(24),
    reversed_by_id      UUID,
    reversed_at         TIMESTAMPTZ,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    UNIQUE (session_id, candidate_id),
    CHECK (rule IN ('ONE_TO_ONE','PARTIAL_ONE_TO_ONE','ONE_TO_MANY','MANY_TO_ONE')),
    CHECK (state IN ('PROPOSED','CONFIRMED','COMMITTED','REJECTED','REVERSED','SUPERSEDED')),
    CHECK (row_version > 0)
);
-- A posted payment links to at most one committed bank-line match.
CREATE UNIQUE INDEX IF NOT EXISTS recon_matches_one_committed_link
    ON recon_matches (linked_payment_id) WHERE state = 'COMMITTED' AND linked_payment_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_recon_matches_session
    ON recon_matches (session_id, state);
CREATE INDEX IF NOT EXISTS idx_recon_matches_candidate
    ON recon_matches (entity_id, candidate_id);

DROP TRIGGER IF EXISTS recon_matches_guard ON recon_matches;
CREATE TRIGGER recon_matches_guard BEFORE UPDATE OR DELETE ON recon_matches
    FOR EACH ROW EXECUTE FUNCTION recon_match_guard();

-- ---------------------------------------------------------------------------
-- Match left membership — which bank lines a match consumes (append-only).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS recon_match_lines (
    match_id            UUID NOT NULL REFERENCES recon_matches (match_id),
    bank_line_id        UUID NOT NULL REFERENCES bank_statement_lines (bank_line_id),
    entity_id           UUID NOT NULL,
    PRIMARY KEY (match_id, bank_line_id)
);
CREATE INDEX IF NOT EXISTS idx_recon_match_lines_line
    ON recon_match_lines (bank_line_id);

DROP TRIGGER IF EXISTS recon_match_lines_guard ON recon_match_lines;
CREATE TRIGGER recon_match_lines_guard BEFORE UPDATE OR DELETE ON recon_match_lines
    FOR EACH ROW EXECUTE FUNCTION recon_append_only();

-- ---------------------------------------------------------------------------
-- Audit spines — append-only event logs.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS recon_session_events (
    session_event_id    UUID PRIMARY KEY,
    session_id          UUID NOT NULL REFERENCES recon_sessions (session_id),
    entity_id           UUID NOT NULL,
    seq                 BIGINT NOT NULL,
    kind                VARCHAR(24) NOT NULL,
    detail              JSONB NOT NULL DEFAULT '{}'::jsonb,
    command_id          UUID,
    principal_kind      VARCHAR(24),
    principal_id        UUID,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (session_id, seq),
    CHECK (seq > 0),
    CHECK (kind IN ('OPENED','LINES_ATTACHED','PROPOSALS_GENERATED',
                    'LINE_IGNORED','LINE_PARKED','ADJUSTED',
                    'MATCH_COMMITTED','MATCH_REVERSED','CLOSED','STALE_MARKED'))
);
CREATE INDEX IF NOT EXISTS idx_recon_session_events_session
    ON recon_session_events (session_id, seq);

DROP TRIGGER IF EXISTS recon_session_events_guard ON recon_session_events;
CREATE TRIGGER recon_session_events_guard BEFORE UPDATE OR DELETE ON recon_session_events
    FOR EACH ROW EXECUTE FUNCTION recon_append_only();

CREATE TABLE IF NOT EXISTS recon_match_events (
    match_event_id      UUID PRIMARY KEY,
    match_id            UUID NOT NULL REFERENCES recon_matches (match_id),
    session_id          UUID NOT NULL,
    entity_id           UUID NOT NULL,
    seq                 BIGINT NOT NULL,
    kind                VARCHAR(16) NOT NULL,
    detail              JSONB NOT NULL DEFAULT '{}'::jsonb,
    command_id          UUID,
    principal_kind      VARCHAR(24),
    principal_id        UUID,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (match_id, seq),
    CHECK (seq > 0),
    CHECK (kind IN ('PROPOSED','CONFIRMED','REJECTED','COMMITTED','REVERSED','SUPERSEDED'))
);
CREATE INDEX IF NOT EXISTS idx_recon_match_events_match
    ON recon_match_events (match_id, seq);

DROP TRIGGER IF EXISTS recon_match_events_guard ON recon_match_events;
CREATE TRIGGER recon_match_events_guard BEFORE UPDATE OR DELETE ON recon_match_events
    FOR EACH ROW EXECUTE FUNCTION recon_append_only();

-- ---------------------------------------------------------------------------
-- Adjustments — explicit fee/FX/rounding explanations posted through the
-- normal journal path with their own evidence, never a silent plug.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS recon_adjustments (
    adjustment_id       UUID PRIMARY KEY,
    entity_id           UUID NOT NULL,
    session_id          UUID NOT NULL REFERENCES recon_sessions (session_id),
    bank_line_id        UUID NOT NULL REFERENCES bank_statement_lines (bank_line_id),
    book_id             UUID NOT NULL REFERENCES books (id),
    classification      VARCHAR(16) NOT NULL,
    counterpart_account_id     UUID NOT NULL REFERENCES chart_of_accounts (id),
    counterpart_account_number VARCHAR(31) NOT NULL,
    amount              NUMERIC(28,4) NOT NULL,
    currency            CHAR(3) NOT NULL,
    -- 'DEBIT' when the bank line is money-out (DR counterpart / CR
    -- funding); 'CREDIT' when money-in (DR funding / CR counterpart).
    direction           VARCHAR(8) NOT NULL,
    accounting_date     DATE NOT NULL,
    reason              VARCHAR(255) NOT NULL,
    evidence_id         UUID,
    approval_id         UUID,
    journal_id          UUID,
    journal_number      VARCHAR(63),
    created_command_id  UUID NOT NULL,
    created_by_kind     VARCHAR(24) NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    -- Non-duplicating: one adjustment of a classification per bank line —
    -- the claim exists independent of the request's idempotency key.
    UNIQUE (entity_id, bank_line_id, classification),
    CHECK (classification IN ('FEE','FX_DIFFERENCE','ROUNDING','TRANSFER','OTHER')),
    CHECK (direction IN ('DEBIT','CREDIT')),
    CHECK (amount > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_recon_adjustments_session
    ON recon_adjustments (session_id);
CREATE INDEX IF NOT EXISTS idx_recon_adjustments_line
    ON recon_adjustments (bank_line_id);

DROP TRIGGER IF EXISTS recon_adjustments_guard ON recon_adjustments;
CREATE TRIGGER recon_adjustments_guard BEFORE UPDATE OR DELETE ON recon_adjustments
    FOR EACH ROW EXECUTE FUNCTION recon_adjustment_guard();

-- ---------------------------------------------------------------------------
-- Staleness: a statement line committed inside a CLOSED session's window
-- marks it STALE and appends the audit event — a green badge never
-- survives a backdated bank fact (handoff §12.4).
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION recon_stale_on_bank_line() RETURNS trigger AS $$
DECLARE
    staled recon_sessions%ROWTYPE;
BEGIN
    FOR staled IN
        UPDATE recon_sessions
        SET status = 'STALE', staled_line_id = NEW.bank_line_id,
            stale_at = NOW(), updated_at = NOW(), row_version = row_version + 1
        WHERE entity_id = NEW.entity_id
          AND bank_account_id = NEW.bank_account_id
          AND status = 'CLOSED'
          AND NEW.booking_date BETWEEN window_start AND window_end
        RETURNING *
    LOOP
        -- Serialize the seq allocation per session: two concurrent line
        -- inserts would otherwise read the same MAX(seq) and collide on
        -- UNIQUE (session_id, seq).
        PERFORM pg_advisory_xact_lock(hashtextextended(staled.session_id::text, 0));
        INSERT INTO recon_session_events
            (session_event_id, session_id, entity_id, seq, kind, detail,
             command_id, principal_kind, principal_id)
        VALUES (
            public.uuid_generate_v4(), staled.session_id, staled.entity_id,
            (SELECT COALESCE(MAX(seq), 0) + 1 FROM recon_session_events
             WHERE session_id = staled.session_id),
            'STALE_MARKED',
            jsonb_build_object('staled_line_id', NEW.bank_line_id::text,
                               'line_booking_date', NEW.booking_date::text,
                               'window_start', staled.window_start::text,
                               'window_end', staled.window_end::text),
            NEW.commit_command_id, NULL, NULL);
    END LOOP;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS recon_stale_bank_line ON bank_statement_lines;
CREATE TRIGGER recon_stale_bank_line AFTER INSERT ON bank_statement_lines
    FOR EACH ROW EXECUTE FUNCTION recon_stale_on_bank_line();
