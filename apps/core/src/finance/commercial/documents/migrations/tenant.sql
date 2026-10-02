-- Finance OS commercial document kernel — per-tenant (handoff §10.2–§10.4,
-- §25 C02). Applied with SET LOCAL search_path to the tenant schema; all
-- names intentionally unqualified and every statement idempotent.
--
-- Design contract:
--  * commercial_headers_v2 + commercial_lines_v2 carry the document; the
--    ISSUED snapshot is evidence-citeable (`snapshot_object_key` +
--    `snapshot_digest` + `evidence_id`), never mutated in place.
--  * DRAFT→ISSUED→VOID is the only transition path; DELETE is allowed
--    ONLY on DRAFT rows (void is not deletion, §10.4). Issued facts are
--    trigger-frozen: number, snapshot, totals, journal, party, currency.
--  * Numbering is transactional: commercial_series_counters rows take the
--    series lock and advance inside the issue transaction — a failed
--    issue rolls the allocation back (gapless among committed issues,
--    voided numbers stay recorded). NEVER MAX(number)+1, never a
--    PostgreSQL sequence pretending to be gapless.
--  * schedule/credit/payment/fulfillment are SEPARATE tables with their
--    own states — one status column does not mean everything (§10.2).
--  * No JSON-blob-only monetary storage: every line's quantity, price,
--    discount inputs, net/tax/gross, and tax components live in typed
--    NUMERIC columns; `detail` JSONB is versioned extension metadata.

-- ---------------------------------------------------------------------------
-- Guards
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION commercial_header_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        -- Drafts are discardable; issued/void history is forever.
        IF OLD.status = 'DRAFT' THEN RETURN OLD; END IF;
        RAISE EXCEPTION 'append_only_violation:commercial_headers_v2';
    END IF;
    -- Identity columns never move.
    IF NEW.header_id IS DISTINCT FROM OLD.header_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.document_kind IS DISTINCT FROM OLD.document_kind
       OR NEW.temporary_ref IS DISTINCT FROM OLD.temporary_ref
       OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id THEN
        RAISE EXCEPTION 'frozen_column_violation:commercial_headers_v2';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:commercial_headers_v2';
    END IF;
    IF OLD.status = 'DRAFT' AND NEW.status = 'DRAFT' THEN
        -- The editable window: issue facts must stay empty while drafted.
        -- (`series_id` is draft-pinnable — it is not an issue fact.)
        IF NEW.document_number IS NOT NULL OR NEW.sequence_number IS NOT NULL
           OR NEW.fiscal_year_key IS NOT NULL
           OR NEW.issued_at IS NOT NULL OR NEW.issued_command_id IS NOT NULL
           OR NEW.issued_by_kind IS NOT NULL OR NEW.issued_by_id IS NOT NULL
           OR NEW.snapshot_digest IS NOT NULL OR NEW.evidence_id IS NOT NULL
           OR NEW.journal_id IS NOT NULL OR NEW.void_command_id IS NOT NULL
           OR NEW.voided_at IS NOT NULL THEN
            RAISE EXCEPTION 'draft_numbering_violation:commercial_headers_v2';
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.status = 'DRAFT' AND NEW.status = 'ISSUED' THEN
        -- The issue transition writes the complete fact set atomically.
        IF NEW.document_number IS NULL OR NEW.sequence_number IS NULL
           OR NEW.series_id IS NULL OR NEW.fiscal_year_key IS NULL
           OR NEW.issued_at IS NULL OR NEW.issued_command_id IS NULL
           OR NEW.issued_by_kind IS NULL OR NEW.issued_by_id IS NULL
           OR NEW.snapshot_digest IS NULL OR NEW.evidence_id IS NULL
           OR NEW.accounting_date IS NULL OR NEW.calc_version IS NULL
           OR NEW.policy_version IS NULL THEN
            RAISE EXCEPTION 'issue_incomplete_violation:commercial_headers_v2';
        END IF;
        -- Posting kinds leave no issued header without a journal behind
        -- it; a QUOTE (non-posting) is the only journal-free issue.
        IF NEW.document_kind <> 'QUOTE' AND NEW.journal_id IS NULL THEN
            RAISE EXCEPTION 'issue_incomplete_violation:journal';
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.status = 'ISSUED' THEN
        -- Everything written at issue is frozen forever — only the void
        -- stamps (ISSUED→VOID) and the write-once corrected_by pointer
        -- (ISSUED→ISSUED, cancel-and-replace) may still move.
        IF NEW.document_number IS DISTINCT FROM OLD.document_number
           OR NEW.sequence_number IS DISTINCT FROM OLD.sequence_number
           OR NEW.series_id IS DISTINCT FROM OLD.series_id
           OR NEW.fiscal_year_key IS DISTINCT FROM OLD.fiscal_year_key
           OR NEW.snapshot_digest IS DISTINCT FROM OLD.snapshot_digest
           OR NEW.snapshot_object_key IS DISTINCT FROM OLD.snapshot_object_key
           OR NEW.evidence_id IS DISTINCT FROM OLD.evidence_id
           OR NEW.issued_command_id IS DISTINCT FROM OLD.issued_command_id
           OR NEW.issued_at IS DISTINCT FROM OLD.issued_at
           OR NEW.issued_by_kind IS DISTINCT FROM OLD.issued_by_kind
           OR NEW.issued_by_id IS DISTINCT FROM OLD.issued_by_id
           OR NEW.journal_id IS DISTINCT FROM OLD.journal_id
           OR NEW.party_id IS DISTINCT FROM OLD.party_id
           OR NEW.book_id IS DISTINCT FROM OLD.book_id
           OR NEW.currency IS DISTINCT FROM OLD.currency
           OR NEW.accounting_date IS DISTINCT FROM OLD.accounting_date
           OR NEW.issue_date IS DISTINCT FROM OLD.issue_date
           OR NEW.due_date IS DISTINCT FROM OLD.due_date
           OR NEW.payment_terms_id IS DISTINCT FROM OLD.payment_terms_id
           OR NEW.calc_version IS DISTINCT FROM OLD.calc_version
           OR NEW.policy_version IS DISTINCT FROM OLD.policy_version
           OR NEW.net_total IS DISTINCT FROM OLD.net_total
           OR NEW.tax_total IS DISTINCT FROM OLD.tax_total
           OR NEW.gross_total IS DISTINCT FROM OLD.gross_total
           OR NEW.extended_total IS DISTINCT FROM OLD.extended_total
           OR NEW.discount_total IS DISTINCT FROM OLD.discount_total
           OR NEW.rounding_residual IS DISTINCT FROM OLD.rounding_residual
           OR NEW.memo IS DISTINCT FROM OLD.memo
           OR NEW.source_channel IS DISTINCT FROM OLD.source_channel
           OR NEW.original_header_id IS DISTINCT FROM OLD.original_header_id
           OR NEW.independent_credit_reason
              IS DISTINCT FROM OLD.independent_credit_reason
           OR NEW.doc_discount_percent IS DISTINCT FROM OLD.doc_discount_percent
           OR NEW.doc_discount_amount IS DISTINCT FROM OLD.doc_discount_amount
           OR NEW.detail IS DISTINCT FROM OLD.detail THEN
            RAISE EXCEPTION 'frozen_issue_violation:commercial_headers_v2';
        END IF;
        IF NEW.status = 'VOID' THEN
            IF NEW.void_command_id IS NULL OR NEW.voided_at IS NULL
               OR OLD.void_command_id IS NOT NULL THEN
                RAISE EXCEPTION 'void_incomplete_violation:commercial_headers_v2';
            END IF;
            RETURN NEW;
        END IF;
        IF NEW.status = 'ISSUED' THEN
            -- Write-once superseded-by stamp only; void stays unset.
            IF NEW.void_command_id IS NOT NULL OR NEW.voided_at IS NOT NULL
               OR NEW.void_journal_id IS NOT NULL OR NEW.void_reason IS NOT NULL THEN
                RAISE EXCEPTION 'void_stamp_violation:commercial_headers_v2';
            END IF;
            IF NEW.corrected_by_header_id IS DISTINCT FROM OLD.corrected_by_header_id
               AND OLD.corrected_by_header_id IS NOT NULL THEN
                RAISE EXCEPTION 'frozen_issue_violation:commercial_headers_v2';
            END IF;
            RETURN NEW;
        END IF;
        RAISE EXCEPTION 'status_transition_violation:commercial_headers_v2:%:%', OLD.status, NEW.status;
    END IF;
    RAISE EXCEPTION 'status_transition_violation:commercial_headers_v2:%:%', OLD.status, NEW.status;
END
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION commercial_line_guard() RETURNS trigger AS $$
DECLARE
    parent_status VARCHAR(15);
BEGIN
    IF TG_OP = 'DELETE' THEN
        SELECT status INTO parent_status FROM commercial_headers_v2
            WHERE header_id = OLD.header_id;
        IF parent_status = 'DRAFT' THEN RETURN OLD; END IF;
        RAISE EXCEPTION 'append_only_violation:commercial_lines_v2';
    END IF;
    SELECT status INTO parent_status FROM commercial_headers_v2
        WHERE header_id = NEW.header_id;
    IF parent_status IS NULL OR parent_status <> 'DRAFT' THEN
        RAISE EXCEPTION 'frozen_issue_violation:commercial_lines_v2';
    END IF;
    IF TG_OP = 'INSERT' THEN RETURN NEW; END IF;
    IF NEW.line_id IS DISTINCT FROM OLD.line_id
       OR NEW.header_id IS DISTINCT FROM OLD.header_id
       OR NEW.ordinal IS DISTINCT FROM OLD.ordinal THEN
        RAISE EXCEPTION 'frozen_column_violation:commercial_lines_v2';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION commercial_line_tax_guard() RETURNS trigger AS $$
DECLARE
    parent_status VARCHAR(15);
BEGIN
    IF TG_OP = 'DELETE' THEN
        SELECT h.status INTO parent_status
            FROM commercial_headers_v2 h
            JOIN commercial_lines_v2 l ON l.header_id = h.header_id
            WHERE l.line_id = OLD.line_id;
        IF parent_status = 'DRAFT' THEN RETURN OLD; END IF;
        RAISE EXCEPTION 'append_only_violation:commercial_line_taxes';
    END IF;
    SELECT h.status INTO parent_status
        FROM commercial_headers_v2 h
        JOIN commercial_lines_v2 l ON l.header_id = h.header_id
        WHERE l.line_id = NEW.line_id;
    IF parent_status IS NULL OR parent_status <> 'DRAFT' THEN
        RAISE EXCEPTION 'frozen_issue_violation:commercial_line_taxes';
    END IF;
    IF TG_OP = 'INSERT' THEN RETURN NEW; END IF;
    RAISE EXCEPTION 'append_only_violation:commercial_line_taxes';
END
$$ LANGUAGE plpgsql;

-- The numbering counter only advances; it is never deleted or reset.
CREATE OR REPLACE FUNCTION commercial_counter_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:commercial_series_counters';
    END IF;
    IF NEW.series_id IS DISTINCT FROM OLD.series_id
       OR NEW.fiscal_year_key IS DISTINCT FROM OLD.fiscal_year_key THEN
        RAISE EXCEPTION 'frozen_column_violation:commercial_series_counters';
    END IF;
    IF NEW.next_number < OLD.next_number THEN
        RAISE EXCEPTION 'counter_regression_violation:commercial_series_counters';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- Schedule rows: settlement state transitions only; amounts/dates frozen.
CREATE OR REPLACE FUNCTION commercial_schedule_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:commercial_document_schedules';
    END IF;
    IF NEW.schedule_id IS DISTINCT FROM OLD.schedule_id
       OR NEW.header_id IS DISTINCT FROM OLD.header_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.due_date IS DISTINCT FROM OLD.due_date
       OR NEW.amount IS DISTINCT FROM OLD.amount THEN
        RAISE EXCEPTION 'frozen_column_violation:commercial_document_schedules';
    END IF;
    IF OLD.state = 'SETTLED' OR OLD.state = 'CANCELLED' THEN
        RAISE EXCEPTION 'terminal_state_violation:commercial_document_schedules';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:commercial_document_schedules';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- Fulfillment rows: state + quantity moves only; identity frozen.
CREATE OR REPLACE FUNCTION commercial_fulfillment_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:commercial_document_fulfillments';
    END IF;
    IF NEW.fulfillment_id IS DISTINCT FROM OLD.fulfillment_id
       OR NEW.header_id IS DISTINCT FROM OLD.header_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.quantity_ordered IS DISTINCT FROM OLD.quantity_ordered THEN
        RAISE EXCEPTION 'frozen_column_violation:commercial_document_fulfillments';
    END IF;
    IF OLD.state IN ('FULFILLED', 'CANCELLED') THEN
        RAISE EXCEPTION 'terminal_state_violation:commercial_document_fulfillments';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:commercial_document_fulfillments';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

-- ---------------------------------------------------------------------------
-- Document series + transactional counters (§10.4)
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS commercial_document_series (
    series_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    document_kind VARCHAR(15) NOT NULL,
    code VARCHAR(31) NOT NULL,
    label VARCHAR(127) NOT NULL,
    -- STRICT: gap-preserving audit profile (issued+voided numbers must
    -- reconstruct a contiguous sequence). RELAXED: the same transactional
    -- mechanism; the profile merely stops demanding continuity audits.
    fiscal_profile VARCHAR(15) NOT NULL DEFAULT 'STRICT',
    -- CONTINUOUS: one counter per series. PER_FISCAL_YEAR: one counter
    -- per (series, fiscal-year code of the accounting date).
    numbering_scope VARCHAR(15) NOT NULL DEFAULT 'CONTINUOUS',
    prefix VARCHAR(15) NOT NULL DEFAULT '',
    next_number_start BIGINT NOT NULL DEFAULT 1,
    -- When set, issue refuses to proceed without a bound approval.
    requires_approval BOOLEAN NOT NULL DEFAULT FALSE,
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, document_kind, code),
    CHECK (document_kind IN ('INVOICE', 'BILL', 'QUOTE', 'CREDIT_NOTE', 'DEBIT_NOTE')),
    CHECK (fiscal_profile IN ('STRICT', 'RELAXED')),
    CHECK (numbering_scope IN ('CONTINUOUS', 'PER_FISCAL_YEAR')),
    CHECK (next_number_start > 0),
    CHECK (row_version > 0)
);

CREATE TABLE IF NOT EXISTS commercial_series_counters (
    series_id UUID NOT NULL
        REFERENCES commercial_document_series (series_id),
    -- 'CONTINUOUS' or the covering fiscal-year code when PER_FISCAL_YEAR.
    fiscal_year_key VARCHAR(15) NOT NULL,
    next_number BIGINT NOT NULL,
    -- Diagnostics: the command that last advanced this counter.
    allocated_by UUID,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (series_id, fiscal_year_key),
    CHECK (next_number > 0)
);

DROP TRIGGER IF EXISTS commercial_series_counters_guard ON commercial_series_counters;
CREATE TRIGGER commercial_series_counters_guard BEFORE UPDATE OR DELETE
    ON commercial_series_counters
    FOR EACH ROW EXECUTE FUNCTION commercial_counter_guard();

-- ---------------------------------------------------------------------------
-- Headers (§10.2)
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS commercial_headers_v2 (
    header_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    document_kind VARCHAR(15) NOT NULL,
    status VARCHAR(15) NOT NULL DEFAULT 'DRAFT',
    -- Actors + scope.
    party_id UUID REFERENCES parties (party_id),
    book_id UUID REFERENCES books (id),
    -- Numbering (NULL while DRAFT).
    series_id UUID REFERENCES commercial_document_series (series_id),
    document_number VARCHAR(63),
    temporary_ref VARCHAR(31) NOT NULL,
    fiscal_year_key VARCHAR(15),
    sequence_number BIGINT,
    -- Dates.
    accounting_date DATE,
    issue_date DATE,
    due_date DATE,
    currency VARCHAR(3) NOT NULL,
    payment_terms_id UUID REFERENCES payment_terms (payment_terms_id),
    -- Document-level discount inputs (§10.3) — at most one set.
    doc_discount_percent NUMERIC(9,6),
    doc_discount_amount NUMERIC(28,4),
    -- Corrections.
    original_header_id UUID REFERENCES commercial_headers_v2 (header_id),
    independent_credit_reason VARCHAR(255),
    corrected_by_header_id UUID REFERENCES commercial_headers_v2 (header_id),
    -- The immutable issued snapshot: digest + citeable evidence object.
    calc_version VARCHAR(63),
    policy_version VARCHAR(63),
    snapshot_digest TEXT,
    snapshot_object_key VARCHAR(255),
    evidence_id UUID,
    issued_command_id UUID,
    issued_at TIMESTAMPTZ,
    issued_by_kind VARCHAR(24),
    issued_by_id UUID,
    -- Posting.
    journal_id UUID,
    -- Void (write-once stamps).
    void_command_id UUID,
    voided_at TIMESTAMPTZ,
    void_journal_id UUID,
    void_reason VARCHAR(255),
    -- Frozen totals (zeros while DRAFT — recalculated into lines at edit
    -- and finalized at issue).
    extended_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    discount_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    net_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    tax_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    gross_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    rounding_residual NUMERIC(28,4) NOT NULL DEFAULT 0,
    memo TEXT NOT NULL DEFAULT '',
    source_channel VARCHAR(15) NOT NULL DEFAULT 'API',
    -- Versioned extension metadata — never the only store of money facts.
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_command_id UUID NOT NULL,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    CHECK (document_kind IN ('INVOICE', 'BILL', 'QUOTE', 'CREDIT_NOTE', 'DEBIT_NOTE')),
    CHECK (status IN ('DRAFT', 'ISSUED', 'VOID')),
    CHECK (source_channel IN ('API', 'WEB', 'EMAIL', 'BATCH_IMPORT', 'ASYNC')),
    CHECK (doc_discount_percent IS NULL OR doc_discount_amount IS NULL),
    CHECK (doc_discount_percent IS NULL OR
           (doc_discount_percent >= 0 AND doc_discount_percent <= 100)),
    CHECK (doc_discount_amount IS NULL OR doc_discount_amount >= 0),
    -- §10.4: a correction document references its original or carries an
    -- explicit independent-credit/debit reason.
    CHECK (document_kind NOT IN ('CREDIT_NOTE', 'DEBIT_NOTE')
           OR original_header_id IS NOT NULL
           OR independent_credit_reason IS NOT NULL),
    CHECK (row_version > 0),
    CHECK (sequence_number IS NULL OR sequence_number > 0)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_headers_v2_number
    ON commercial_headers_v2 (entity_id, document_number)
    WHERE document_number IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_headers_v2_sequence
    ON commercial_headers_v2 (entity_id, series_id, fiscal_year_key, sequence_number)
    WHERE sequence_number IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_headers_v2_status
    ON commercial_headers_v2 (entity_id, status, document_kind, party_id);
CREATE INDEX IF NOT EXISTS idx_headers_v2_original
    ON commercial_headers_v2 (original_header_id) WHERE original_header_id IS NOT NULL;

DROP TRIGGER IF EXISTS commercial_headers_v2_guard ON commercial_headers_v2;
CREATE TRIGGER commercial_headers_v2_guard BEFORE UPDATE OR DELETE
    ON commercial_headers_v2
    FOR EACH ROW EXECUTE FUNCTION commercial_header_guard();

-- ---------------------------------------------------------------------------
-- Lines (§10.2) — typed columns for every monetary fact.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS commercial_lines_v2 (
    line_id UUID PRIMARY KEY,
    header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    entity_id UUID NOT NULL,
    -- Stable position: the residual-attribution + tax line_seq key.
    ordinal INTEGER NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    catalog_item_id UUID REFERENCES catalog_items (catalog_item_id),
    account_id UUID REFERENCES chart_of_accounts (id),
    quantity NUMERIC(28,8) NOT NULL,
    unit_price NUMERIC(28,8) NOT NULL,
    discount_percent NUMERIC(9,6) NOT NULL DEFAULT 0,
    -- Calculator outputs (draft = preview values; frozen at issue).
    extended NUMERIC(28,4) NOT NULL DEFAULT 0,
    line_discount NUMERIC(28,4) NOT NULL DEFAULT 0,
    doc_discount_share NUMERIC(28,4) NOT NULL DEFAULT 0,
    tax_base NUMERIC(28,4) NOT NULL DEFAULT 0,
    net_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    tax_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    gross_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    tax_code VARCHAR(31),
    tax_mode VARCHAR(15),
    uom_code VARCHAR(31),
    -- Provenance into a source system line (§10.2 source line ref).
    source_line_ref VARCHAR(63),
    dimension_set_id UUID,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (header_id, ordinal),
    CHECK (ordinal > 0),
    CHECK (quantity > 0),
    CHECK (unit_price >= 0),
    CHECK (discount_percent >= 0 AND discount_percent <= 100),
    CHECK (net_amount >= 0 AND tax_amount >= 0 AND gross_amount >= 0),
    CHECK (gross_amount = net_amount + tax_amount),
    CHECK (tax_mode IS NULL OR tax_mode IN ('EXCLUSIVE', 'INCLUSIVE')),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_lines_v2_header
    ON commercial_lines_v2 (header_id, ordinal);
CREATE INDEX IF NOT EXISTS idx_lines_v2_item
    ON commercial_lines_v2 (catalog_item_id) WHERE catalog_item_id IS NOT NULL;

DROP TRIGGER IF EXISTS commercial_lines_v2_guard ON commercial_lines_v2;
CREATE TRIGGER commercial_lines_v2_guard BEFORE INSERT OR UPDATE OR DELETE
    ON commercial_lines_v2
    FOR EACH ROW EXECUTE FUNCTION commercial_line_guard();

-- Per-line tax component breakdown — the frozen tax snapshot (§10.2).
CREATE TABLE IF NOT EXISTS commercial_line_taxes (
    line_tax_id UUID PRIMARY KEY,
    line_id UUID NOT NULL REFERENCES commercial_lines_v2 (line_id),
    header_id UUID NOT NULL,
    entity_id UUID NOT NULL,
    component_ordinal INTEGER NOT NULL,
    tax_code VARCHAR(31) NOT NULL,
    component_name VARCHAR(127) NOT NULL,
    rate VARCHAR(31) NOT NULL,
    account_number VARCHAR(31) NOT NULL,
    tax_amount NUMERIC(28,4) NOT NULL,
    jurisdiction VARCHAR(2),
    registration_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (line_id, component_ordinal),
    CHECK (component_ordinal > 0),
    CHECK (tax_amount >= 0)
);
CREATE INDEX IF NOT EXISTS idx_line_taxes_header
    ON commercial_line_taxes (header_id, line_id);

DROP TRIGGER IF EXISTS commercial_line_taxes_guard ON commercial_line_taxes;
CREATE TRIGGER commercial_line_taxes_guard BEFORE INSERT OR UPDATE OR DELETE
    ON commercial_line_taxes
    FOR EACH ROW EXECUTE FUNCTION commercial_line_tax_guard();

-- ---------------------------------------------------------------------------
-- Separate concerns (§10.2): schedule / credit / payment / fulfillment.
-- ---------------------------------------------------------------------------

-- The due-settlement plan materialized at issue (one or more installments).
CREATE TABLE IF NOT EXISTS commercial_document_schedules (
    schedule_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    seq INTEGER NOT NULL,
    due_date DATE NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    -- Early-settlement incentive snapshot from payment terms.
    early_discount_percent NUMERIC(9,6),
    early_discount_before DATE,
    state VARCHAR(15) NOT NULL DEFAULT 'OPEN',
    settled_command_id UUID,
    settled_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (header_id, seq),
    CHECK (seq > 0),
    CHECK (amount >= 0),
    CHECK (state IN ('OPEN', 'SETTLED', 'CANCELLED')),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_doc_schedules_due
    ON commercial_document_schedules (entity_id, state, due_date);

DROP TRIGGER IF EXISTS commercial_document_schedules_guard
    ON commercial_document_schedules;
CREATE TRIGGER commercial_document_schedules_guard BEFORE UPDATE OR DELETE
    ON commercial_document_schedules
    FOR EACH ROW EXECUTE FUNCTION commercial_schedule_guard();

-- Credit linkage: every credit/debit note references its original, or
-- carries an explicit independent-credit reason (§10.4). The append-only
-- fact; settlement application is the allocation lane's (§11.3).
CREATE TABLE IF NOT EXISTS commercial_document_credits (
    credit_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    -- The credit/debit note itself.
    credit_header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    -- The document it corrects (NULL iff independent-credit reason set).
    target_header_id UUID REFERENCES commercial_headers_v2 (header_id),
    applied_amount NUMERIC(28,4) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    reason VARCHAR(255),
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (credit_header_id, target_header_id),
    CHECK (applied_amount > 0),
    CHECK (target_header_id IS NOT NULL OR reason IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_doc_credits_target
    ON commercial_document_credits (target_header_id);

-- Settlement facts: receipts/payments applied to this document. Written
-- by the allocation lane (§11.3/§11.4) — the shape is fixed here so a
-- document's derived settlement state is queryable without a status blob.
CREATE TABLE IF NOT EXISTS commercial_document_payments (
    payment_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    schedule_id UUID REFERENCES commercial_document_schedules (schedule_id),
    amount NUMERIC(28,4) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    accounting_date DATE NOT NULL,
    -- The settlement lane's deterministic identity for dedupe.
    settlement_ref VARCHAR(63),
    state VARCHAR(15) NOT NULL DEFAULT 'RECORDED',
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    CHECK (amount > 0),
    CHECK (state IN ('RECORDED', 'REVERSED'))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_doc_payments_ref
    ON commercial_document_payments (entity_id, settlement_ref)
    WHERE settlement_ref IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_doc_payments_header
    ON commercial_document_payments (header_id);

-- Fulfillment/delivery state: one row per issued document; the
-- fulfillment lane advances it. Kept separate from financial state.
CREATE TABLE IF NOT EXISTS commercial_document_fulfillments (
    fulfillment_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    state VARCHAR(15) NOT NULL DEFAULT 'NOT_STARTED',
    quantity_ordered NUMERIC(28,8) NOT NULL DEFAULT 0,
    quantity_fulfilled NUMERIC(28,8) NOT NULL DEFAULT 0,
    fulfilled_command_id UUID,
    fulfilled_at TIMESTAMPTZ,
    cancelled_command_id UUID,
    cancelled_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (header_id),
    CHECK (state IN ('NOT_STARTED', 'PARTIAL', 'FULFILLED', 'CANCELLED')),
    CHECK (quantity_ordered >= 0 AND quantity_fulfilled >= 0),
    CHECK (quantity_fulfilled <= quantity_ordered),
    CHECK (row_version > 0)
);

DROP TRIGGER IF EXISTS commercial_document_fulfillments_guard
    ON commercial_document_fulfillments;
CREATE TRIGGER commercial_document_fulfillments_guard BEFORE UPDATE OR DELETE
    ON commercial_document_fulfillments
    FOR EACH ROW EXECUTE FUNCTION commercial_fulfillment_guard();

-- Issued-document snapshots: the durable store behind the
-- `commercial-snapshots` evidence locator. `payload` is TEXT so the
-- canonical bytes a digest was computed over are retrievable verbatim
-- (JSONB would not preserve key order). Write-once: no UPDATE path —
-- a header is issued at most once and the row is insert-only by use.
CREATE TABLE IF NOT EXISTS commercial_document_snapshots (
    header_id          UUID PRIMARY KEY REFERENCES commercial_headers_v2 (header_id),
    entity_id          UUID NOT NULL,
    document_kind      VARCHAR(32) NOT NULL,
    document_number    VARCHAR(64) NOT NULL,
    snapshot_digest    CHAR(64) NOT NULL,
    object_key         VARCHAR(255) NOT NULL,
    payload            TEXT NOT NULL,
    issued_command_id  UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (object_key)
);
CREATE INDEX IF NOT EXISTS idx_doc_snapshots_entity
    ON commercial_document_snapshots (entity_id, created_at);
