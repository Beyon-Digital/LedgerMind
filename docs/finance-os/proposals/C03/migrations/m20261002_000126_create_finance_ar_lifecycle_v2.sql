-- Finance OS receivables lane (C03) — customer open items, settlement
-- sources, allocation events (the balance truth), the per-item lifecycle
-- journal, and bounded quote→invoice conversion (handoff §11).
--
-- The receivable open item materializes from an ISSUED commercial
-- document (C02); drafts and non-posting kinds never create one. The
-- allocation event rows are the truth — `open_amount` /
-- `allocated_total` / `residual` are derived figures kept consistent by
-- CHECK constraints and rebuilt only inside the typed commands that own
-- them. All DDL is idempotent; the canonical copy for the tenant_template
-- migration is byte-identical to this file.

-- ---------------------------------------------------------------------------
-- Open items (§11.3): one row per issued receivable document. Origin facts
-- are write-once; lifecycle moves only through the guarded transition
-- table; `open_amount = original_amount - allocated_total` is enforced as
-- a CHECK so the materialized balance can never drift from the events.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION ar_open_item_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'ar_open_items is append-only; rows close through the typed lifecycle';
    END IF;
    IF TG_OP = 'UPDATE' THEN
        -- Origin facts are frozen forever (immutable origin, §11.3).
        IF NEW.open_item_id IS DISTINCT FROM OLD.open_item_id
           OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
           OR NEW.origin_header_id IS DISTINCT FROM OLD.origin_header_id
           OR NEW.party_id IS DISTINCT FROM OLD.party_id
           OR NEW.book_id IS DISTINCT FROM OLD.book_id
           OR NEW.document_number IS DISTINCT FROM OLD.document_number
           OR NEW.currency IS DISTINCT FROM OLD.currency
           OR NEW.original_amount IS DISTINCT FROM OLD.original_amount
           OR NEW.posted_date IS DISTINCT FROM OLD.posted_date
           OR NEW.due_date IS DISTINCT FROM OLD.due_date
           OR NEW.early_discount_percent IS DISTINCT FROM OLD.early_discount_percent
           OR NEW.early_discount_before IS DISTINCT FROM OLD.early_discount_before
           OR NEW.control_account_id IS DISTINCT FROM OLD.control_account_id
           OR NEW.control_account_number IS DISTINCT FROM OLD.control_account_number
           OR NEW.issue_journal_id IS DISTINCT FROM OLD.issue_journal_id
           OR NEW.snapshot_digest IS DISTINCT FROM OLD.snapshot_digest
           OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
           OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
            RAISE EXCEPTION 'ar_open_items origin facts are write-once';
        END IF;
        IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
            RAISE EXCEPTION 'ar_open_items row_version must increment by exactly 1';
        END IF;
        -- Lifecycle transitions. Reversal events legitimately reopen
        -- SETTLED/WRITTEN_OFF rows; a VOIDED close is terminal because the
        -- origin document can never come back.
        IF NEW.lifecycle IS DISTINCT FROM OLD.lifecycle THEN
            IF OLD.lifecycle = 'CLOSED' AND OLD.close_kind = 'VOIDED' THEN
                RAISE EXCEPTION 'voided open items are terminal';
            END IF;
            IF NOT (
                (OLD.lifecycle = 'OPEN' AND NEW.lifecycle IN ('SETTLED','WRITTEN_OFF','CLOSED'))
             OR (OLD.lifecycle = 'SETTLED' AND NEW.lifecycle IN ('OPEN','CLOSED'))
             OR (OLD.lifecycle = 'WRITTEN_OFF' AND NEW.lifecycle IN ('OPEN','CLOSED'))
             OR (OLD.lifecycle = 'CLOSED' AND NEW.lifecycle = 'OPEN')
            ) THEN
                RAISE EXCEPTION 'illegal ar_open_items lifecycle transition: % -> %',
                    OLD.lifecycle, NEW.lifecycle;
            END IF;
        END IF;
        IF NEW.dispute_state IS DISTINCT FROM OLD.dispute_state THEN
            IF NOT (
                (OLD.dispute_state = 'NONE' AND NEW.dispute_state = 'DISPUTED')
             OR (OLD.dispute_state = 'DISPUTED' AND NEW.dispute_state IN ('RESOLVED','DISPUTED'))
             OR (OLD.dispute_state = 'RESOLVED' AND NEW.dispute_state = 'DISPUTED')
            ) THEN
                RAISE EXCEPTION 'illegal ar_open_items dispute transition: % -> %',
                    OLD.dispute_state, NEW.dispute_state;
            END IF;
        END IF;
        RETURN NEW;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TABLE IF NOT EXISTS ar_open_items (
    open_item_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    -- Immutable origin (§11.3): the issued receivable document.
    origin_header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    party_id UUID NOT NULL REFERENCES parties (party_id),
    book_id UUID NOT NULL REFERENCES books (id),
    document_number VARCHAR(63) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    original_amount NUMERIC(28,4) NOT NULL,
    posted_date DATE NOT NULL,
    -- Frozen at materialization from the issued schedule (C01 terms +
    -- C02 issue snapshot) — the aging input never drifts.
    due_date DATE NOT NULL,
    early_discount_percent NUMERIC(9,6),
    early_discount_before DATE,
    control_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    control_account_number VARCHAR(31) NOT NULL,
    issue_journal_id UUID NOT NULL,
    snapshot_digest TEXT NOT NULL,
    lifecycle VARCHAR(15) NOT NULL DEFAULT 'OPEN',
    -- Dispute is a separate axis from the money lifecycle: a disputed
    -- item still accrues allocations (cash may arrive mid-dispute) but
    -- cannot be written off or closed while contested.
    dispute_state VARCHAR(15) NOT NULL DEFAULT 'NONE',
    dispute_reason VARCHAR(255),
    dispute_work_item_id UUID,
    promised_date DATE,
    promise_note VARCHAR(255),
    -- Derived figures (the allocation events are the truth); the CHECK
    -- keeps the materialization honest.
    allocated_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    open_amount NUMERIC(28,4) NOT NULL,
    -- Monotone per-item event counter feeding ar_open_item_events.seq
    -- and ar_allocation_events.seq — linearized under the row lock.
    event_seq BIGINT NOT NULL DEFAULT 0,
    settled_at TIMESTAMPTZ,
    closed_at TIMESTAMPTZ,
    closed_command_id UUID,
    close_kind VARCHAR(15),
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, origin_header_id),
    CHECK (lifecycle IN ('OPEN','SETTLED','WRITTEN_OFF','CLOSED')),
    CHECK (dispute_state IN ('NONE','DISPUTED','RESOLVED')),
    CHECK ((lifecycle = 'CLOSED') = (close_kind IS NOT NULL)),
    CHECK (close_kind IS NULL OR close_kind IN ('MANUAL','VOIDED')),
    CHECK (original_amount > 0),
    CHECK (allocated_total >= 0),
    CHECK (open_amount >= 0),
    CHECK (open_amount = original_amount - allocated_total),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_ar_open_items_party
    ON ar_open_items (entity_id, party_id, lifecycle);
CREATE INDEX IF NOT EXISTS idx_ar_open_items_due
    ON ar_open_items (entity_id, lifecycle, due_date);
CREATE INDEX IF NOT EXISTS idx_ar_open_items_disputed
    ON ar_open_items (entity_id, dispute_state) WHERE dispute_state = 'DISPUTED';

DROP TRIGGER IF EXISTS ar_open_items_guard ON ar_open_items;
CREATE TRIGGER ar_open_items_guard BEFORE INSERT OR UPDATE OR DELETE
    ON ar_open_items
    FOR EACH ROW EXECUTE FUNCTION ar_open_item_guard();

-- ---------------------------------------------------------------------------
-- Settlement sources (§11.3): the counterpart side of an allocation —
-- a receipt declaration (C05 owns the money journal), a credit note
-- (issued through C02's correction commands), a write-off absorption, or
-- a void absorption. `residual = declared_total - allocated_total` is
-- CHECK-enforced.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION ar_settlement_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'ar_settlement_sources is append-only; sources reverse through events';
    END IF;
    IF TG_OP = 'UPDATE' THEN
        IF NEW.settlement_id IS DISTINCT FROM OLD.settlement_id
           OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
           OR NEW.kind IS DISTINCT FROM OLD.kind
           OR NEW.source_ref IS DISTINCT FROM OLD.source_ref
           OR NEW.party_id IS DISTINCT FROM OLD.party_id
           OR NEW.book_id IS DISTINCT FROM OLD.book_id
           OR NEW.currency IS DISTINCT FROM OLD.currency
           OR NEW.declared_total IS DISTINCT FROM OLD.declared_total
           OR NEW.accounting_date IS DISTINCT FROM OLD.accounting_date
           OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
           OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
            RAISE EXCEPTION 'ar_settlement_sources identity facts are write-once';
        END IF;
        -- journal_id is write-once: NULL -> value, never rewritten.
        IF NEW.journal_id IS DISTINCT FROM OLD.journal_id
           AND OLD.journal_id IS NOT NULL THEN
            RAISE EXCEPTION 'ar_settlement_sources journal_id is write-once';
        END IF;
        IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
            RAISE EXCEPTION 'ar_settlement_sources row_version must increment by exactly 1';
        END IF;
        IF NEW.lifecycle IS DISTINCT FROM OLD.lifecycle THEN
            IF OLD.lifecycle = 'REVERSED' THEN
                RAISE EXCEPTION 'reversed settlement sources are terminal';
            END IF;
            IF NOT (
                (OLD.lifecycle = 'OPEN' AND NEW.lifecycle IN ('EXHAUSTED','REVERSED'))
             OR (OLD.lifecycle = 'EXHAUSTED' AND NEW.lifecycle IN ('OPEN','REVERSED'))
            ) THEN
                RAISE EXCEPTION 'illegal ar_settlement_sources lifecycle transition: % -> %',
                    OLD.lifecycle, NEW.lifecycle;
            END IF;
        END IF;
        RETURN NEW;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TABLE IF NOT EXISTS ar_settlement_sources (
    settlement_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    kind VARCHAR(15) NOT NULL,
    -- The settlement lane's stable identity: receipt reference, credit
    -- note header id, write-off key, or the voided document id.
    source_ref VARCHAR(127) NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    book_id UUID REFERENCES books (id),
    currency VARCHAR(3) NOT NULL,
    declared_total NUMERIC(28,4) NOT NULL,
    allocated_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    residual NUMERIC(28,4) NOT NULL,
    accounting_date DATE NOT NULL,
    journal_id UUID,
    lifecycle VARCHAR(15) NOT NULL DEFAULT 'OPEN',
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, kind, source_ref),
    CHECK (kind IN ('RECEIPT','CREDIT_NOTE','WRITE_OFF','VOID_ABSORB')),
    CHECK (lifecycle IN ('OPEN','EXHAUSTED','REVERSED')),
    CHECK (declared_total > 0),
    CHECK (allocated_total >= 0 AND allocated_total <= declared_total),
    CHECK (residual = declared_total - allocated_total),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_ar_settlements_party
    ON ar_settlement_sources (entity_id, party_id, kind);
CREATE INDEX IF NOT EXISTS idx_ar_settlements_lifecycle
    ON ar_settlement_sources (entity_id, lifecycle);

DROP TRIGGER IF EXISTS ar_settlement_sources_guard ON ar_settlement_sources;
CREATE TRIGGER ar_settlement_sources_guard BEFORE INSERT OR UPDATE OR DELETE
    ON ar_settlement_sources
    FOR EACH ROW EXECUTE FUNCTION ar_settlement_guard();

-- ---------------------------------------------------------------------------
-- Allocation events (§11.3): the append-only journal tying a settlement
-- to an open item. APPLY rows carry the positive allocated amount;
-- REVERSAL rows carry the same positive amount and point at the APPLY
-- they undo — amounts are never edited in place (FIN-018).
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION ar_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION '% is append-only; reversals are new events', TG_TABLE_NAME;
END;
$$ LANGUAGE plpgsql;

CREATE TABLE IF NOT EXISTS ar_allocation_events (
    allocation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    open_item_id UUID NOT NULL REFERENCES ar_open_items (open_item_id),
    settlement_id UUID NOT NULL REFERENCES ar_settlement_sources (settlement_id),
    -- Ordinal in the open item's event stream (ar_open_items.event_seq).
    seq BIGINT NOT NULL,
    kind VARCHAR(15) NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    accounting_date DATE NOT NULL,
    -- The commercial_document_payments row this APPLY materialized
    -- (receipt-kind allocations only).
    payment_id UUID,
    journal_id UUID,
    reverses_allocation_id UUID REFERENCES ar_allocation_events (allocation_id),
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (kind IN ('APPLY','REVERSAL')),
    CHECK (amount > 0),
    CHECK ((kind = 'REVERSAL') = (reverses_allocation_id IS NOT NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_ar_allocations_item_seq
    ON ar_allocation_events (open_item_id, seq);
CREATE UNIQUE INDEX IF NOT EXISTS idx_ar_allocations_reverse_once
    ON ar_allocation_events (reverses_allocation_id)
    WHERE reverses_allocation_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_ar_allocations_settlement
    ON ar_allocation_events (settlement_id);
CREATE INDEX IF NOT EXISTS idx_ar_allocations_item
    ON ar_allocation_events (open_item_id);

DROP TRIGGER IF EXISTS ar_allocation_events_guard ON ar_allocation_events;
CREATE TRIGGER ar_allocation_events_guard BEFORE UPDATE OR DELETE
    ON ar_allocation_events
    FOR EACH ROW EXECUTE FUNCTION ar_append_only();

-- ---------------------------------------------------------------------------
-- Open-item lifecycle journal (§11.2): every transition writes one row —
-- the per-item event stream is the audit spine the detail API replays.
-- seq comes from the item's locked event_seq counter (never a MAX()).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS ar_open_item_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    open_item_id UUID NOT NULL REFERENCES ar_open_items (open_item_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(24) NOT NULL,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    allocation_id UUID REFERENCES ar_allocation_events (allocation_id),
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (open_item_id, seq),
    CHECK (seq > 0),
    CHECK (kind IN ('MATERIALIZED','ALLOCATED','UNALLOCATED','DISPUTED',
                    'DISPUTE_RESOLVED','PROMISE_SET','WRITTEN_OFF',
                    'CLOSED','REOPENED'))
);
CREATE INDEX IF NOT EXISTS idx_ar_item_events_item
    ON ar_open_item_events (open_item_id, seq);

DROP TRIGGER IF EXISTS ar_open_item_events_guard ON ar_open_item_events;
CREATE TRIGGER ar_open_item_events_guard BEFORE UPDATE OR DELETE
    ON ar_open_item_events
    FOR EACH ROW EXECUTE FUNCTION ar_append_only();

-- ---------------------------------------------------------------------------
-- Quote → invoice conversion (§25 C03 "order-to-invoice"): one invoice
-- may be drafted from one issued quote — the bound row is the conversion
-- record, idempotent by natural key.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS ar_document_conversions (
    conversion_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    quote_header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    invoice_header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, quote_header_id),
    UNIQUE (invoice_header_id)
);
CREATE INDEX IF NOT EXISTS idx_ar_conversions_invoice
    ON ar_document_conversions (invoice_header_id);

DROP TRIGGER IF EXISTS ar_document_conversions_guard ON ar_document_conversions;
CREATE TRIGGER ar_document_conversions_guard BEFORE UPDATE OR DELETE
    ON ar_document_conversions
    FOR EACH ROW EXECUTE FUNCTION ar_append_only();
