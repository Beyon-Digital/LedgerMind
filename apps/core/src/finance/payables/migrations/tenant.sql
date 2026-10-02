-- C04 — Payables lifecycle tenant schema (§11.2/§11.3). Five owned
-- tables: ap_bills (the intake/approval aggregate bound to a received
-- BILL draft) + ap_bill_events (append-only journal), ap_open_items,
-- ap_settlement_sources, ap_allocation_events + ap_open_item_events
-- (append-only). Mirrors finance/receivables' DDL conventions:
-- VARCHAR+CHECK column vocab, SAME named guard functions (same body,
-- renamed ap_*), all statements idempotent. Foreign keys follow C02's
-- convention of referencing commercial_headers_v2 where the origin is a
-- commercial document.

-- ---------------------------------------------------------------------
-- ap_bills — the bill intake/approval aggregate
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS ap_bills (
    bill_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    -- The received commercial BILL document (a DRAFT until post).
    header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    party_id UUID NOT NULL REFERENCES parties (party_id),
    book_id UUID,
    vendor_reference VARCHAR(127) NOT NULL,
    vendor_ref_norm VARCHAR(127) NOT NULL,
    -- Slot in the (party, vendor_ref_norm) group — 0 first registration.
    ref_serial INTEGER NOT NULL DEFAULT 0,
    vendor_invoice_date DATE NOT NULL,
    received_channel VARCHAR(32) NOT NULL,
    -- The uploaded source bill — an evidence object (P09), write-once.
    evidence_id UUID,
    -- Declared intake facts for duplicate comparison.
    currency VARCHAR(3) NOT NULL,
    declared_total NUMERIC(28,4) NOT NULL,
    -- Payee pin: beneficiary detail revision observed at registration.
    beneficiary_id UUID,
    beneficiary_revision BIGINT,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'RECEIVED',
    duplicate_state VARCHAR(10) NOT NULL DEFAULT 'NONE',
    duplicate_work_item_id UUID,
    duplicate_of_bill_id UUID,
    -- The bound P10 approval for payables.bill.post.
    approval_id UUID,
    planned_accounting_date DATE,
    request_nonce BIGINT NOT NULL DEFAULT 1,
    -- Post stamps — write-once.
    document_number VARCHAR(63),
    issue_journal_id UUID,
    snapshot_digest VARCHAR(64),
    open_item_id UUID,
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, header_id),
    UNIQUE (entity_id, party_id, vendor_ref_norm, ref_serial),
    CHECK (lifecycle IN ('RECEIVED','SUBMITTED','APPROVED','REJECTED',
                         'POSTED','CANCELLED','DUPLICATE')),
    CHECK (duplicate_state IN ('NONE','SUSPECT','OVERRIDDEN','CONFIRMED')),
    CHECK (received_channel IN ('API','EMAIL','SCAN','BATCH_IMPORT','EDI','PORTAL')),
    CHECK (declared_total >= 0),
    CHECK (ref_serial >= 0),
    CHECK (request_nonce > 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0),
    -- Origin facts are present at registration.
    CHECK (vendor_ref_norm = upper(trim(vendor_reference))),
    CHECK (length(vendor_ref_norm) > 0)
);
CREATE INDEX IF NOT EXISTS idx_ap_bills_party ON ap_bills (entity_id, party_id);
CREATE INDEX IF NOT EXISTS idx_ap_bills_ref ON ap_bills (entity_id, party_id, vendor_ref_norm);
CREATE INDEX IF NOT EXISTS idx_ap_bills_lifecycle ON ap_bills (entity_id, lifecycle);
CREATE UNIQUE INDEX IF NOT EXISTS idx_ap_bills_approval ON ap_bills (approval_id)
    WHERE approval_id IS NOT NULL;

-- ---------------------------------------------------------------------
-- ap_bill_events — the bill's ordered lifecycle journal (append-only)
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS ap_bill_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    bill_id UUID NOT NULL REFERENCES ap_bills (bill_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (bill_id, seq),
    CHECK (kind IN ('REGISTERED','DUPLICATE_FLAGGED','DUPLICATE_RESOLVED',
                    'SUBMITTED','APPROVED','REJECTED','POSTED','CANCELLED')),
    CHECK (seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_ap_bill_events_bill ON ap_bill_events (bill_id, seq);

-- ---------------------------------------------------------------------
-- ap_open_items — the payable open item (§11.3 open-items primitive)
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS ap_open_items (
    open_item_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    -- Immutable origin fact: the issued payable document.
    origin_header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    -- The registering bill when one drove the post (NULL for an
    -- out-of-band issue the controller hook converged).
    bill_id UUID,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    book_id UUID NOT NULL REFERENCES books (id),
    document_number VARCHAR(63) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    original_amount NUMERIC(28,4) NOT NULL,
    posted_date DATE NOT NULL,
    -- Frozen at materialization from the issued schedule row.
    due_date DATE NOT NULL,
    early_discount_percent NUMERIC(10,6),
    early_discount_before DATE,
    control_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    control_account_number VARCHAR(32) NOT NULL,
    issue_journal_id UUID NOT NULL REFERENCES book_journals (id),
    snapshot_digest VARCHAR(64) NOT NULL,
    -- The payee pin carried from the bill — payment lanes re-verify.
    beneficiary_id UUID,
    beneficiary_revision BIGINT,
    lifecycle VARCHAR(12) NOT NULL DEFAULT 'OPEN',
    hold_state VARCHAR(10) NOT NULL DEFAULT 'NONE',
    hold_reason VARCHAR(255),
    hold_work_item_id UUID,
    -- Derived balances: allocation events are the truth; the CHECK keeps
    -- the materialization honest.
    allocated_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    open_amount NUMERIC(28,4) NOT NULL,
    event_seq BIGINT NOT NULL DEFAULT 0,
    settled_at TIMESTAMPTZ,
    closed_at TIMESTAMPTZ,
    closed_command_id UUID,
    close_kind VARCHAR(10),
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, origin_header_id),
    UNIQUE (entity_id, document_number),
    CHECK (original_amount > 0),
    CHECK (allocated_total >= 0 AND allocated_total <= original_amount),
    CHECK (open_amount = original_amount - allocated_total),
    CHECK (open_amount >= 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0),
    CHECK (lifecycle IN ('OPEN','SETTLED','WRITTEN_OFF','CLOSED')),
    CHECK (hold_state IN ('NONE','ON_HOLD')),
    CHECK (hold_state <> 'ON_HOLD' OR hold_reason IS NOT NULL),
    CHECK (close_kind IS NULL OR close_kind IN ('MANUAL','VOIDED')),
    CHECK (close_kind IS NULL OR lifecycle = 'CLOSED'),
    CHECK (lifecycle <> 'CLOSED' OR closed_at IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_ap_open_items_due ON ap_open_items (entity_id, due_date, open_item_id);
CREATE INDEX IF NOT EXISTS idx_ap_open_items_party ON ap_open_items (entity_id, party_id);
CREATE INDEX IF NOT EXISTS idx_ap_open_items_bill ON ap_open_items (bill_id) WHERE bill_id IS NOT NULL;

-- ---------------------------------------------------------------------
-- ap_settlement_sources — what can satisfy a payable: declared payments,
-- issued vendor debit notes, and the write-off/void absorb records
-- internal commands create (§11.3 settlements primitive).
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS ap_settlement_sources (
    settlement_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    kind VARCHAR(15) NOT NULL,
    -- The settlement lane's stable identity for dedupe (payment ref /
    -- debit-note header id / write-off key / voided header id).
    source_ref VARCHAR(128) NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    book_id UUID REFERENCES books (id),
    currency VARCHAR(3) NOT NULL,
    -- The amount the source may allocate; DECLARED fact at insert.
    declared_total NUMERIC(28,4) NOT NULL,
    allocated_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    residual NUMERIC(28,4) NOT NULL,
    accounting_date DATE NOT NULL,
    journal_id UUID,
    -- A declared payment's payee pin: applies re-verify it against the
    -- beneficiary revision chain (bank-detail moves block allocation).
    beneficiary_id UUID,
    beneficiary_revision BIGINT,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'OPEN',
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, kind, source_ref),
    CHECK (kind IN ('PAYMENT','DEBIT_NOTE','WRITE_OFF','VOID_ABSORB')),
    CHECK (declared_total > 0),
    CHECK (allocated_total >= 0 AND allocated_total <= declared_total),
    CHECK (residual = declared_total - allocated_total),
    CHECK (lifecycle IN ('OPEN','EXHAUSTED','REVERSED')),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_ap_settlement_party ON ap_settlement_sources (entity_id, party_id);

-- ---------------------------------------------------------------------
-- ap_allocation_events — the append-only truth (§11.3)
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS ap_allocation_events (
    allocation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    open_item_id UUID NOT NULL REFERENCES ap_open_items (open_item_id),
    settlement_id UUID NOT NULL REFERENCES ap_settlement_sources (settlement_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(10) NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    accounting_date DATE NOT NULL,
    -- For PAYMENT-kind allocations: the mirrored
    -- commercial_document_payments row (the document-level fact).
    payment_id UUID,
    -- For WRITE_OFF-kind allocations: the write-off journal.
    journal_id UUID,
    reverses_allocation_id UUID REFERENCES ap_allocation_events (allocation_id),
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (kind IN ('APPLY','REVERSAL')),
    CHECK (amount > 0),
    CHECK (seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_ap_allocations_item ON ap_allocation_events (open_item_id, seq);
CREATE INDEX IF NOT EXISTS idx_ap_allocations_settlement ON ap_allocation_events (settlement_id, seq);
CREATE UNIQUE INDEX IF NOT EXISTS idx_ap_allocations_reversal ON ap_allocation_events (reverses_allocation_id)
    WHERE reverses_allocation_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_ap_allocations_payment ON ap_allocation_events (payment_id)
    WHERE payment_id IS NOT NULL;

-- ---------------------------------------------------------------------
-- ap_open_item_events — the item's ordered lifecycle journal
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS ap_open_item_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    open_item_id UUID NOT NULL REFERENCES ap_open_items (open_item_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    allocation_id UUID REFERENCES ap_allocation_events (allocation_id),
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (open_item_id, seq),
    CHECK (kind IN ('MATERIALIZED','ALLOCATED','UNALLOCATED','HOLD_PLACED',
                    'HOLD_RELEASED','WRITTEN_OFF','CLOSED','REOPENED')),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- Guard triggers (named-guard convention from the sibling lanes):
-- append-only journals, write-once origin facts, lane-driven columns,
-- lifecycle whitelists, forward-only versions.
-- ---------------------------------------------------------------------

-- Append-only enforcement for the event journals.
CREATE OR REPLACE FUNCTION ap_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'ap journal tables are append-only';
END;
$$ LANGUAGE plpgsql;

-- Bill guard: origin facts and post stamps write-once; lifecycle moves
-- only along the declared edges; duplicate axis via the lane's commands;
-- forward-only version.
CREATE OR REPLACE FUNCTION ap_bill_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'ap_bills row_version must advance by exactly 1';
    END IF;
    -- Origin facts are write-once.
    IF NEW.header_id <> OLD.header_id
        OR NEW.party_id <> OLD.party_id
        OR NEW.vendor_ref_norm <> OLD.vendor_ref_norm
        OR NEW.ref_serial <> OLD.ref_serial
        OR NEW.vendor_invoice_date <> OLD.vendor_invoice_date
        OR NEW.received_channel <> OLD.received_channel
        OR NEW.currency <> OLD.currency
        OR NEW.declared_total <> OLD.declared_total
        OR NEW.evidence_id IS DISTINCT FROM OLD.evidence_id
        OR NEW.beneficiary_id IS DISTINCT FROM OLD.beneficiary_id
        OR NEW.beneficiary_revision IS DISTINCT FROM OLD.beneficiary_revision
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'ap_bills origin facts are write-once';
    END IF;
    -- Lifecycle transitions — terminal states never leave.
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'RECEIVED'  AND NEW.lifecycle IN ('SUBMITTED','CANCELLED','DUPLICATE'))
         OR (OLD.lifecycle = 'SUBMITTED' AND NEW.lifecycle IN ('APPROVED','REJECTED','CANCELLED','DUPLICATE'))
         OR (OLD.lifecycle = 'REJECTED'  AND NEW.lifecycle IN ('SUBMITTED','DUPLICATE'))
         OR (OLD.lifecycle = 'APPROVED'  AND NEW.lifecycle IN ('POSTED','CANCELLED','DUPLICATE'))
        ) THEN
            RAISE EXCEPTION 'ap_bills lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    -- Post stamps write only on the POSTED edge and never change after.
    IF NEW.lifecycle <> 'POSTED' THEN
        IF NEW.document_number IS NOT NULL OR NEW.issue_journal_id IS NOT NULL
            OR NEW.snapshot_digest IS NOT NULL OR NEW.open_item_id IS NOT NULL THEN
            RAISE EXCEPTION 'ap_bills post stamps require the POSTED lifecycle';
        END IF;
    ELSE
        IF NEW.document_number IS NULL OR NEW.issue_journal_id IS NULL
            OR NEW.snapshot_digest IS NULL OR NEW.open_item_id IS NULL THEN
            RAISE EXCEPTION 'ap_bills POSTED requires its journal/number/snapshot stamps';
        END IF;
        IF OLD.lifecycle = 'POSTED'
            AND (OLD.document_number IS DISTINCT FROM NEW.document_number
            OR OLD.issue_journal_id IS DISTINCT FROM NEW.issue_journal_id
            OR OLD.snapshot_digest IS DISTINCT FROM NEW.snapshot_digest
            OR OLD.open_item_id IS DISTINCT FROM NEW.open_item_id) THEN
            RAISE EXCEPTION 'ap_bills post stamps are write-once';
        END IF;
    END IF;
    -- event_seq is monotonic, +1 per event appended.
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'ap_bills event_seq is monotonic';
    END IF;
    -- The duplicate axis only moves through the lane's typed commands:
    -- NONE -> SUSPECT on a fuzzy flag; SUSPECT -> OVERRIDDEN or
    -- CONFIRMED on review. An OVERRIDDEN row stays reviewable — a
    -- reviewer may still CONFIRM it (the override was wrong).
    -- CONFIRMED is terminal (a fresh registration writes its own row
    -- rather than re-editing the flag).
    IF NEW.duplicate_state <> OLD.duplicate_state THEN
        IF NOT (
            (OLD.duplicate_state = 'NONE'       AND NEW.duplicate_state = 'SUSPECT')
         OR (OLD.duplicate_state = 'SUSPECT'    AND NEW.duplicate_state IN ('OVERRIDDEN','CONFIRMED'))
         OR (OLD.duplicate_state = 'OVERRIDDEN' AND NEW.duplicate_state = 'CONFIRMED')
        ) THEN
            RAISE EXCEPTION 'ap_bills duplicate_state transition % -> % is not permitted',
                OLD.duplicate_state, NEW.duplicate_state;
        END IF;
    END IF;
    -- A CONFIRMED duplicate is always terminal-DUPLICATE.
    IF NEW.duplicate_state = 'CONFIRMED' AND NEW.lifecycle <> 'DUPLICATE' THEN
        RAISE EXCEPTION 'ap_bills CONFIRMED duplicates terminate as DUPLICATE';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS ap_bills_guard ON ap_bills;
CREATE TRIGGER ap_bills_guard BEFORE UPDATE ON ap_bills
    FOR EACH ROW EXECUTE FUNCTION ap_bill_guard();

-- Open item guard: origin facts write-once, derived-balance fields move
-- only through the lane, forward-only version.
CREATE OR REPLACE FUNCTION ap_open_item_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'ap_open_items row_version must advance by exactly 1';
    END IF;
    IF NEW.open_item_id <> OLD.open_item_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.origin_header_id <> OLD.origin_header_id
        OR NEW.bill_id IS DISTINCT FROM OLD.bill_id
        OR NEW.party_id <> OLD.party_id
        OR NEW.book_id <> OLD.book_id
        OR NEW.document_number <> OLD.document_number
        OR NEW.currency <> OLD.currency
        OR NEW.original_amount <> OLD.original_amount
        OR NEW.posted_date <> OLD.posted_date
        OR NEW.due_date <> OLD.due_date
        OR NEW.control_account_id <> OLD.control_account_id
        OR NEW.issue_journal_id <> OLD.issue_journal_id
        OR NEW.snapshot_digest <> OLD.snapshot_digest
        OR NEW.beneficiary_id IS DISTINCT FROM OLD.beneficiary_id
        OR NEW.beneficiary_revision IS DISTINCT FROM OLD.beneficiary_revision
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'ap_open_items origin facts are write-once';
    END IF;
    -- Lifecycle transitions — CLOSED is terminal, SETTLED/WRITTEN_OFF may
    -- reopen on a reversal.
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle IN ('OPEN','SETTLED')   AND NEW.lifecycle IN ('SETTLED','WRITTEN_OFF','CLOSED','OPEN'))
         OR (OLD.lifecycle = 'WRITTEN_OFF'         AND NEW.lifecycle = 'OPEN')
        ) THEN
            RAISE EXCEPTION 'ap_open_items lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    -- The hold axis only moves through the lane's typed commands.
    IF NEW.hold_state <> OLD.hold_state THEN
        IF NOT (
            (OLD.hold_state = 'NONE'    AND NEW.hold_state = 'ON_HOLD')
         OR (OLD.hold_state = 'ON_HOLD' AND NEW.hold_state = 'NONE')
        ) THEN
            RAISE EXCEPTION 'ap_open_items hold_state transition % -> % is not permitted',
                OLD.hold_state, NEW.hold_state;
        END IF;
    END IF;
    -- event_seq is monotonic.
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'ap_open_items event_seq is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS ap_open_items_guard ON ap_open_items;
CREATE TRIGGER ap_open_items_guard BEFORE UPDATE ON ap_open_items
    FOR EACH ROW EXECUTE FUNCTION ap_open_item_guard();

-- Settlement guard: declared facts write-once; lifecycle only
-- OPEN -> EXHAUSTED/REVERSED, EXHAUSTED -> OPEN (a reversal re-opens).
CREATE OR REPLACE FUNCTION ap_settlement_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'ap_settlement_sources row_version must advance by exactly 1';
    END IF;
    IF NEW.settlement_id <> OLD.settlement_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.kind <> OLD.kind
        OR NEW.source_ref <> OLD.source_ref
        OR NEW.party_id <> OLD.party_id
        OR NEW.currency <> OLD.currency
        OR NEW.declared_total <> OLD.declared_total
        OR NEW.accounting_date <> OLD.accounting_date
        OR NEW.beneficiary_id IS DISTINCT FROM OLD.beneficiary_id
        OR NEW.beneficiary_revision IS DISTINCT FROM OLD.beneficiary_revision
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'ap_settlement_sources origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'OPEN'      AND NEW.lifecycle IN ('EXHAUSTED','REVERSED'))
         OR (OLD.lifecycle = 'EXHAUSTED' AND NEW.lifecycle = 'OPEN')
        ) THEN
            RAISE EXCEPTION 'ap_settlement_sources lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS ap_settlements_guard ON ap_settlement_sources;
CREATE TRIGGER ap_settlements_guard BEFORE UPDATE ON ap_settlement_sources
    FOR EACH ROW EXECUTE FUNCTION ap_settlement_guard();

DROP TRIGGER IF EXISTS ap_bill_events_append ON ap_bill_events;
CREATE TRIGGER ap_bill_events_append BEFORE UPDATE OR DELETE ON ap_bill_events
    FOR EACH ROW EXECUTE FUNCTION ap_append_only();

DROP TRIGGER IF EXISTS ap_allocations_append ON ap_allocation_events;
CREATE TRIGGER ap_allocations_append BEFORE UPDATE OR DELETE ON ap_allocation_events
    FOR EACH ROW EXECUTE FUNCTION ap_append_only();

DROP TRIGGER IF EXISTS ap_item_events_append ON ap_open_item_events;
CREATE TRIGGER ap_item_events_append BEFORE UPDATE OR DELETE ON ap_open_item_events
    FOR EACH ROW EXECUTE FUNCTION ap_append_only();
