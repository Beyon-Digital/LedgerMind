-- O02 — Procurement commitments and partial receipts tenant schema
-- (handoff §13.2/§25). Eleven owned tables:
--
--   proc_budgets            — the single budget authority. Pipeline
--                             stages (reserved → committed → accrued →
--                             invoiced → paid) are disjoint buckets;
--                             `released` is a disposal counter back to
--                             headroom, never a stage. `remaining` is
--                             derived (limit − Σ pipeline) — nothing
--                             overlapping is ever summed.
--   proc_budget_events      — append-only stage-transition journal;
--                             every move is (from_stage → to_stage,
--                             amount) idempotent on dedupe_key.
--   proc_requisitions       — spend intent; on approval it holds a
--  proc_requisition_lines     RESERVED hold (or parks SUBMITTED with a
--  proc_requisition_events    shortfall WorkItem when hard headroom is
--                             short).
--   proc_purchase_orders    — the commitment aggregate. Approval moves
--   proc_po_lines             budget available/reserved → committed and
--   proc_po_events            produces ZERO ledger effect (no journal).
--                             Counters on po_lines carry the explicit
--                             partial-receipt / partial-bill / return /
--                             cancelled / over-receipt-tolerance state.
--   proc_receipts           — goods receipts, service acceptances, and
--   proc_receipt_lines        returns. Deduped on (po, doc_kind, ref);
--   proc_receipt_events       over-ceiling receipts land
--                             PENDING_TOLERANCE until an approver
--                             decides.
--
-- Conventions mirror finance/payables: VARCHAR+CHECK vocab, idempotent
-- statements, append-only event journals, BEFORE UPDATE guard triggers
-- (write-once origin facts, transition matrices, forward-only
-- row_version). No CREATE INDEX CONCURRENTLY.

-- ---------------------------------------------------------------------
-- proc_budgets — single spend authority per (entity, name[, book])
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proc_budgets (
    budget_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    -- NULL = entity-wide budget.
    book_id UUID,
    name VARCHAR(127) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    enforcement VARCHAR(10) NOT NULL,
    period_start DATE NOT NULL,
    period_end DATE NOT NULL,
    limit_amount NUMERIC(28,4) NOT NULL,
    -- Pipeline stages — disjoint buckets; each currency unit sits in
    -- exactly one at any time.
    reserved NUMERIC(28,4) NOT NULL DEFAULT 0,
    committed NUMERIC(28,4) NOT NULL DEFAULT 0,
    accrued NUMERIC(28,4) NOT NULL DEFAULT 0,
    invoiced NUMERIC(28,4) NOT NULL DEFAULT 0,
    paid NUMERIC(28,4) NOT NULL DEFAULT 0,
    -- Disposal counter: value returned to headroom (never re-pipelined).
    released NUMERIC(28,4) NOT NULL DEFAULT 0,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'ACTIVE',
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, name),
    CHECK (enforcement IN ('HARD','SOFT','ADVISORY')),
    CHECK (lifecycle IN ('ACTIVE','CLOSED')),
    CHECK (period_end > period_start),
    CHECK (limit_amount >= 0),
    CHECK (reserved >= 0 AND committed >= 0 AND accrued >= 0
           AND invoiced >= 0 AND paid >= 0 AND released >= 0),
    -- HARD budgets can never overspend; SOFT/ADVISORY show negative
    -- headroom honestly.
    CHECK (enforcement <> 'HARD'
           OR limit_amount - (reserved + committed + accrued + invoiced + paid) >= 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proc_budgets_scope ON proc_budgets (entity_id, book_id);

-- ---------------------------------------------------------------------
-- proc_budget_events — the stage journal (append-only; the materialized
-- counters on proc_budgets must equal replaying this spine)
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proc_budget_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    budget_id UUID NOT NULL REFERENCES proc_budgets (budget_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(10) NOT NULL,
    -- NULL from_stage = drawn from available headroom; from_stage is
    -- stored explicitly on RELEASE (reserved|committed).
    from_stage VARCHAR(10),
    to_stage VARCHAR(10) NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    -- Attribution: 'REQUISITION' | 'PURCHASE_ORDER' | 'PO_LINE' |
    -- 'RECEIPT_LINE' | 'INVOICE_REF' | 'SETTLEMENT_REF' | 'BUDGET_ADMIN'.
    source_kind VARCHAR(24) NOT NULL,
    source_id VARCHAR(64) NOT NULL,
    -- Semantic dedupe anchor — replays/converged writes hit this unique
    -- key, so a transition can only ever be journaled once.
    dedupe_key VARCHAR(255) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, budget_id, seq),
    UNIQUE (entity_id, budget_id, dedupe_key),
    CHECK (kind IN ('RESERVE','COMMIT','RELEASE','ACCRUE','UNACCRUE',
                    'INVOICE','PAY')),
    CHECK (from_stage IS NULL OR from_stage IN ('RESERVED','COMMITTED',
                                                'ACCRUED','INVOICED','PAID')),
    CHECK (to_stage IN ('RESERVED','COMMITTED','ACCRUED','INVOICED',
                        'PAID','RELEASED')),
    CHECK (amount > 0),
    CHECK (seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_proc_budget_events_source
    ON proc_budget_events (entity_id, source_kind, source_id);

-- ---------------------------------------------------------------------
-- proc_requisitions — spend intent + budget reservation
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proc_requisitions (
    requisition_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID,
    budget_id UUID REFERENCES proc_budgets (budget_id),
    party_id UUID REFERENCES parties (party_id),
    requester_id UUID NOT NULL,
    requester_kind VARCHAR(16) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    estimated_total NUMERIC(28,4) NOT NULL,
    needed_by DATE,
    justification VARCHAR(1024),
    lifecycle VARCHAR(12) NOT NULL DEFAULT 'DRAFT',
    approval_id UUID,
    request_nonce BIGINT NOT NULL DEFAULT 1,
    -- Mirror of the RESERVED-stage hold for this requisition.
    reserved_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    converted_po_id UUID,
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    CHECK (lifecycle IN ('DRAFT','SUBMITTED','APPROVED','REJECTED',
                         'CANCELLED','CONVERTED')),
    CHECK (estimated_total >= 0),
    CHECK (reserved_amount >= 0),
    CHECK (request_nonce > 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proc_requisitions_entity
    ON proc_requisitions (entity_id, lifecycle);
CREATE UNIQUE INDEX IF NOT EXISTS idx_proc_requisitions_approval
    ON proc_requisitions (approval_id) WHERE approval_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS proc_requisition_lines (
    requisition_line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    requisition_id UUID NOT NULL REFERENCES proc_requisitions (requisition_id),
    seq INTEGER NOT NULL,
    line_kind VARCHAR(10) NOT NULL,
    description VARCHAR(512) NOT NULL,
    catalog_item_id UUID,
    uom_code VARCHAR(32),
    quantity NUMERIC(28,8) NOT NULL,
    estimated_unit_price NUMERIC(28,8) NOT NULL,
    account_id UUID,
    dimension_set_id UUID,
    UNIQUE (requisition_id, seq),
    CHECK (line_kind IN ('GOODS','SERVICE')),
    CHECK (quantity > 0),
    CHECK (estimated_unit_price >= 0),
    CHECK (seq > 0)
);

CREATE TABLE IF NOT EXISTS proc_requisition_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    requisition_id UUID NOT NULL REFERENCES proc_requisitions (requisition_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (requisition_id, seq),
    CHECK (kind IN ('CREATED','SUBMITTED','APPROVED','REJECTED',
                    'CANCELLED','CONVERTED','BUDGET_DENIED',
                    'RESERVE_RETRIED')),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- proc_purchase_orders — the commitment aggregate
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proc_purchase_orders (
    po_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID,
    -- NULL = standalone PO; set when converted from a requisition
    -- (UNIQUE — one PO per requisition).
    requisition_id UUID REFERENCES proc_requisitions (requisition_id),
    party_id UUID NOT NULL REFERENCES parties (party_id),
    budget_id UUID REFERENCES proc_budgets (budget_id),
    po_ref VARCHAR(64),
    po_ref_norm VARCHAR(64),
    currency VARCHAR(3) NOT NULL,
    committed_total NUMERIC(28,4) NOT NULL,
    -- Mirror of the COMMITTED-stage hold for this PO.
    committed_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    lifecycle VARCHAR(20) NOT NULL DEFAULT 'DRAFT',
    billing_state VARCHAR(10) NOT NULL DEFAULT 'NONE',
    approval_id UUID,
    request_nonce BIGINT NOT NULL DEFAULT 1,
    closed_at TIMESTAMPTZ,
    closed_command_id UUID,
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    CHECK (lifecycle IN ('DRAFT','SUBMITTED','APPROVED','REJECTED',
                         'PARTIALLY_RECEIVED','RECEIVED','CLOSED',
                         'CANCELLED')),
    CHECK (billing_state IN ('NONE','PARTIAL','FULL')),
    CHECK (committed_total >= 0),
    CHECK (committed_amount >= 0),
    CHECK (request_nonce > 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0),
    CHECK (po_ref_norm IS NULL OR po_ref_norm = upper(trim(po_ref)))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_proc_po_requisition
    ON proc_purchase_orders (entity_id, requisition_id)
    WHERE requisition_id IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_proc_po_ref
    ON proc_purchase_orders (entity_id, po_ref_norm)
    WHERE po_ref_norm IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_proc_po_approval
    ON proc_purchase_orders (approval_id) WHERE approval_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_proc_po_entity
    ON proc_purchase_orders (entity_id, lifecycle);
CREATE INDEX IF NOT EXISTS idx_proc_po_party
    ON proc_purchase_orders (entity_id, party_id);

CREATE TABLE IF NOT EXISTS proc_po_lines (
    po_line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    po_id UUID NOT NULL REFERENCES proc_purchase_orders (po_id),
    requisition_line_id UUID REFERENCES proc_requisition_lines (requisition_line_id),
    seq INTEGER NOT NULL,
    line_kind VARCHAR(10) NOT NULL,
    description VARCHAR(512) NOT NULL,
    catalog_item_id UUID,
    uom_code VARCHAR(32),
    ordered_qty NUMERIC(28,8) NOT NULL,
    unit_price NUMERIC(28,8) NOT NULL,
    extended_amount NUMERIC(28,4) NOT NULL,
    received_qty NUMERIC(28,8) NOT NULL DEFAULT 0,
    returned_qty NUMERIC(28,8) NOT NULL DEFAULT 0,
    billed_qty NUMERIC(28,8) NOT NULL DEFAULT 0,
    billed_value NUMERIC(28,4) NOT NULL DEFAULT 0,
    paid_value NUMERIC(28,4) NOT NULL DEFAULT 0,
    cancelled_qty NUMERIC(28,8) NOT NULL DEFAULT 0,
    over_tolerance_pct NUMERIC(9,6) NOT NULL DEFAULT 0,
    receivable_ceiling NUMERIC(28,8) NOT NULL,
    breach_state VARCHAR(10) NOT NULL DEFAULT 'NONE',
    breach_work_item_id UUID,
    account_id UUID,
    dimension_set_id UUID,
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (po_id, seq),
    CHECK (line_kind IN ('GOODS','SERVICE')),
    CHECK (ordered_qty > 0),
    CHECK (unit_price >= 0),
    CHECK (extended_amount >= 0),
    CHECK (over_tolerance_pct >= 0),
    CHECK (receivable_ceiling >= ordered_qty),
    CHECK (received_qty >= 0 AND received_qty <= receivable_ceiling),
    -- billed + returned ≤ received: can't bill un-received or
    -- return already-billed goods.
    CHECK (returned_qty >= 0 AND billed_qty + returned_qty <= received_qty),
    CHECK (billed_qty >= 0 AND billed_value >= 0 AND paid_value >= 0),
    -- cancellation covers only outstanding (never received/returned).
    CHECK (cancelled_qty >= 0
           AND cancelled_qty <= GREATEST(0::numeric,
                ordered_qty - received_qty + returned_qty)),
    CHECK (breach_state IN ('NONE','FLAGGED','APPROVED','REJECTED')),
    CHECK (seq > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proc_po_lines_po ON proc_po_lines (po_id, seq);
CREATE INDEX IF NOT EXISTS idx_proc_po_lines_reqline
    ON proc_po_lines (requisition_line_id)
    WHERE requisition_line_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS proc_po_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    po_id UUID NOT NULL REFERENCES proc_purchase_orders (po_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (po_id, seq),
    CHECK (kind IN ('CREATED','SUBMITTED','APPROVED','REJECTED',
                    'RECEIPT_POSTED','RETURN_POSTED','RECEIVED','CLOSED',
                    'CANCELLED','BILLED','PAID','TOLERANCE_FLAGGED',
                    'TOLERANCE_RESOLVED','BUDGET_DENIED',
                    'COMMIT_RETRIED')),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- proc_receipts — goods receipts / service acceptances / returns
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proc_receipts (
    receipt_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    po_id UUID NOT NULL REFERENCES proc_purchase_orders (po_id),
    doc_kind VARCHAR(10) NOT NULL,
    receipt_ref VARCHAR(127) NOT NULL,
    ref_norm VARCHAR(127) NOT NULL,
    doc_date DATE NOT NULL,
    recorded_by_id UUID NOT NULL,
    recorded_by_kind VARCHAR(16) NOT NULL,
    lifecycle VARCHAR(20) NOT NULL,
    tolerance_work_item_id UUID,
    evidence_id UUID,
    decided_by_id UUID,
    decided_at TIMESTAMPTZ,
    decided_command_id UUID,
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    -- The dedupe anchor: one physical document per (po, kind, ref).
    UNIQUE (entity_id, po_id, doc_kind, ref_norm),
    CHECK (doc_kind IN ('RECEIPT','RETURN')),
    CHECK (lifecycle IN ('POSTED','PENDING_TOLERANCE','REJECTED')),
    CHECK (ref_norm = upper(trim(receipt_ref))),
    CHECK (length(ref_norm) > 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proc_receipts_po ON proc_receipts (po_id, doc_kind);

CREATE TABLE IF NOT EXISTS proc_receipt_lines (
    receipt_line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    receipt_id UUID NOT NULL REFERENCES proc_receipts (receipt_id),
    po_line_id UUID NOT NULL REFERENCES proc_po_lines (po_line_id),
    seq INTEGER NOT NULL,
    kind VARCHAR(20) NOT NULL,
    quantity NUMERIC(28,8) NOT NULL,
    unit_price NUMERIC(28,8) NOT NULL,
    value_amount NUMERIC(28,4) NOT NULL,
    -- One line per PO line per receipt document — part of the dedupe
    -- identity.
    UNIQUE (receipt_id, po_line_id),
    CHECK (kind IN ('GOODS_RECEIPT','SERVICE_ACCEPTANCE','GOODS_RETURN')),
    CHECK (quantity > 0),
    CHECK (unit_price >= 0),
    CHECK (value_amount >= 0),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- proc_link_refs — downstream-lane identity anchors. `mark_billed` and
-- `mark_paid` dedupe per (po_line, ref_kind, ref) so a repeated bill or
-- settlement link can never double-apply quantities or stage moves,
-- whether or not the PO carries a budget.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proc_link_refs (
    link_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    po_id UUID NOT NULL REFERENCES proc_purchase_orders (po_id),
    po_line_id UUID NOT NULL REFERENCES proc_po_lines (po_line_id),
    ref_kind VARCHAR(10) NOT NULL,
    ref VARCHAR(127) NOT NULL,
    qty NUMERIC(28,8) NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, po_line_id, ref_kind, ref),
    CHECK (ref_kind IN ('INVOICE','SETTLEMENT')),
    CHECK (qty > 0),
    CHECK (amount >= 0),
    CHECK (length(ref) > 0)
);
CREATE INDEX IF NOT EXISTS idx_proc_link_refs_po ON proc_link_refs (po_id, ref_kind);

CREATE TABLE IF NOT EXISTS proc_receipt_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    receipt_id UUID NOT NULL REFERENCES proc_receipts (receipt_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (receipt_id, seq),
    CHECK (kind IN ('RECORDED','POSTED','PENDING_TOLERANCE','APPROVED',
                    'REJECTED')),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- Guard triggers (named-guard convention from the sibling lanes).
-- ---------------------------------------------------------------------

-- Append-only enforcement for the event journals.
CREATE OR REPLACE FUNCTION proc_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'proc journal tables are append-only';
END;
$$ LANGUAGE plpgsql;

-- Budget guard: the budget's origin facts are write-once (a revision is
-- a new budget — close + create); lifecycle ACTIVE → CLOSED only; stage
-- counters only move through the lane (row_version advances exactly 1).
CREATE OR REPLACE FUNCTION proc_budget_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proc_budgets row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.name <> OLD.name
        OR NEW.book_id IS DISTINCT FROM OLD.book_id
        OR NEW.currency <> OLD.currency
        OR NEW.enforcement <> OLD.enforcement
        OR NEW.period_start <> OLD.period_start
        OR NEW.period_end <> OLD.period_end
        OR NEW.limit_amount <> OLD.limit_amount
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proc_budgets origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (OLD.lifecycle = 'ACTIVE' AND NEW.lifecycle = 'CLOSED') THEN
            RAISE EXCEPTION 'proc_budgets lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'proc_budgets event_seq is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proc_budgets_guard ON proc_budgets;
CREATE TRIGGER proc_budgets_guard BEFORE UPDATE ON proc_budgets
    FOR EACH ROW EXECUTE FUNCTION proc_budget_guard();

-- Requisition guard: origin facts write-once; lifecycle along the
-- declared edges (terminal states never leave); request_nonce and
-- event_seq monotonic.
CREATE OR REPLACE FUNCTION proc_requisition_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proc_requisitions row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.book_id IS DISTINCT FROM OLD.book_id
        OR NEW.budget_id IS DISTINCT FROM OLD.budget_id
        OR NEW.party_id IS DISTINCT FROM OLD.party_id
        OR NEW.requester_id <> OLD.requester_id
        OR NEW.requester_kind <> OLD.requester_kind
        OR NEW.currency <> OLD.currency
        OR NEW.estimated_total <> OLD.estimated_total
        OR NEW.needed_by IS DISTINCT FROM OLD.needed_by
        OR NEW.justification IS DISTINCT FROM OLD.justification
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proc_requisitions origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'DRAFT'     AND NEW.lifecycle IN ('SUBMITTED','CANCELLED'))
         OR (OLD.lifecycle = 'SUBMITTED' AND NEW.lifecycle IN ('APPROVED','REJECTED','CANCELLED'))
         OR (OLD.lifecycle = 'REJECTED'  AND NEW.lifecycle = 'SUBMITTED')
         OR (OLD.lifecycle = 'APPROVED'  AND NEW.lifecycle IN ('CONVERTED','CANCELLED'))
        ) THEN
            RAISE EXCEPTION 'proc_requisitions lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    IF NEW.request_nonce < OLD.request_nonce THEN
        RAISE EXCEPTION 'proc_requisitions request_nonce is monotonic';
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'proc_requisitions event_seq is monotonic';
    END IF;
    -- A reservation may only be released downward to zero, and a hold
    -- exists only while the requisition is alive in-flight.
    IF NEW.reserved_amount < 0 THEN
        RAISE EXCEPTION 'proc_requisitions reserved_amount cannot go negative';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proc_requisitions_guard ON proc_requisitions;
CREATE TRIGGER proc_requisitions_guard BEFORE UPDATE ON proc_requisitions
    FOR EACH ROW EXECUTE FUNCTION proc_requisition_guard();

-- Purchase order guard: origin facts write-once; lifecycle along the
-- declared edges; billing axis via the lane's hooks; close stamps
-- write-once.
CREATE OR REPLACE FUNCTION proc_po_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proc_purchase_orders row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.book_id IS DISTINCT FROM OLD.book_id
        OR NEW.requisition_id IS DISTINCT FROM OLD.requisition_id
        OR NEW.party_id <> OLD.party_id
        OR NEW.budget_id IS DISTINCT FROM OLD.budget_id
        OR NEW.po_ref_norm IS DISTINCT FROM OLD.po_ref_norm
        OR NEW.currency <> OLD.currency
        OR NEW.committed_total <> OLD.committed_total
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proc_purchase_orders origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'DRAFT'               AND NEW.lifecycle IN ('SUBMITTED','CANCELLED'))
         OR (OLD.lifecycle = 'SUBMITTED'           AND NEW.lifecycle IN ('APPROVED','REJECTED','CANCELLED'))
         OR (OLD.lifecycle = 'REJECTED'            AND NEW.lifecycle = 'SUBMITTED')
         OR (OLD.lifecycle = 'APPROVED'            AND NEW.lifecycle IN ('PARTIALLY_RECEIVED','RECEIVED','CLOSED','CANCELLED'))
         OR (OLD.lifecycle = 'PARTIALLY_RECEIVED'  AND NEW.lifecycle IN ('RECEIVED','CLOSED','CANCELLED'))
         OR (OLD.lifecycle = 'RECEIVED'            AND NEW.lifecycle IN ('PARTIALLY_RECEIVED','CLOSED'))
        ) THEN
            RAISE EXCEPTION 'proc_purchase_orders lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    IF NEW.billing_state <> OLD.billing_state THEN
        IF NOT (
            (OLD.billing_state = 'NONE'    AND NEW.billing_state IN ('PARTIAL','FULL'))
         OR (OLD.billing_state = 'PARTIAL' AND NEW.billing_state = 'FULL')
        ) THEN
            RAISE EXCEPTION 'proc_purchase_orders billing_state transition % -> % is not permitted',
                OLD.billing_state, NEW.billing_state;
        END IF;
    END IF;
    IF NEW.request_nonce < OLD.request_nonce THEN
        RAISE EXCEPTION 'proc_purchase_orders request_nonce is monotonic';
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'proc_purchase_orders event_seq is monotonic';
    END IF;
    IF NEW.closed_at IS NOT NULL THEN
        IF NEW.lifecycle NOT IN ('CLOSED','CANCELLED') THEN
            RAISE EXCEPTION 'proc_purchase_orders close stamps require CLOSED/CANCELLED';
        END IF;
        IF OLD.closed_at IS NOT NULL AND NEW.closed_at IS DISTINCT FROM OLD.closed_at THEN
            RAISE EXCEPTION 'proc_purchase_orders close stamps are write-once';
        END IF;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proc_po_guard ON proc_purchase_orders;
CREATE TRIGGER proc_po_guard BEFORE UPDATE ON proc_purchase_orders
    FOR EACH ROW EXECUTE FUNCTION proc_po_guard();

-- PO line guard: ordered terms are write-once; counters are monotonic
-- (they can only ever grow); receivable_ceiling only rises (a tolerance
-- approval raises it, never lowers); breach axis resolves forward.
CREATE OR REPLACE FUNCTION proc_po_line_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proc_po_lines row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.po_id <> OLD.po_id
        OR NEW.requisition_line_id IS DISTINCT FROM OLD.requisition_line_id
        OR NEW.seq <> OLD.seq
        OR NEW.line_kind <> OLD.line_kind
        OR NEW.catalog_item_id IS DISTINCT FROM OLD.catalog_item_id
        OR NEW.uom_code IS DISTINCT FROM OLD.uom_code
        OR NEW.ordered_qty <> OLD.ordered_qty
        OR NEW.unit_price <> OLD.unit_price
        OR NEW.extended_amount <> OLD.extended_amount
        OR NEW.over_tolerance_pct <> OLD.over_tolerance_pct
        OR NEW.account_id IS DISTINCT FROM OLD.account_id
        OR NEW.dimension_set_id IS DISTINCT FROM OLD.dimension_set_id THEN
        RAISE EXCEPTION 'proc_po_lines ordered terms are write-once';
    END IF;
    IF NEW.received_qty < OLD.received_qty
        OR NEW.returned_qty < OLD.returned_qty
        OR NEW.billed_qty < OLD.billed_qty
        OR NEW.billed_value < OLD.billed_value
        OR NEW.paid_value < OLD.paid_value
        OR NEW.cancelled_qty < OLD.cancelled_qty THEN
        RAISE EXCEPTION 'proc_po_lines counters are monotonic (no decreases)';
    END IF;
    IF NEW.receivable_ceiling < OLD.receivable_ceiling THEN
        RAISE EXCEPTION 'proc_po_lines receivable_ceiling is monotonic';
    END IF;
    IF NEW.breach_state <> OLD.breach_state THEN
        IF NOT (
            (OLD.breach_state = 'NONE'     AND NEW.breach_state = 'FLAGGED')
         OR (OLD.breach_state = 'FLAGGED'  AND NEW.breach_state IN ('FLAGGED','APPROVED','REJECTED'))
         OR (OLD.breach_state = 'APPROVED' AND NEW.breach_state = 'FLAGGED')
         OR (OLD.breach_state = 'REJECTED' AND NEW.breach_state = 'FLAGGED')
        ) THEN
            RAISE EXCEPTION 'proc_po_lines breach_state transition % -> % is not permitted',
                OLD.breach_state, NEW.breach_state;
        END IF;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proc_po_lines_guard ON proc_po_lines;
CREATE TRIGGER proc_po_lines_guard BEFORE UPDATE ON proc_po_lines
    FOR EACH ROW EXECUTE FUNCTION proc_po_line_guard();

-- Receipt guard: the physical document facts are write-once; lifecycle
-- POSTED terminal, PENDING_TOLERANCE → POSTED|REJECTED only.
CREATE OR REPLACE FUNCTION proc_receipt_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proc_receipts row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.po_id <> OLD.po_id
        OR NEW.doc_kind <> OLD.doc_kind
        OR NEW.receipt_ref <> OLD.receipt_ref
        OR NEW.ref_norm <> OLD.ref_norm
        OR NEW.doc_date <> OLD.doc_date
        OR NEW.recorded_by_id <> OLD.recorded_by_id
        OR NEW.recorded_by_kind <> OLD.recorded_by_kind
        OR NEW.evidence_id IS DISTINCT FROM OLD.evidence_id
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proc_receipts document facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (OLD.lifecycle = 'PENDING_TOLERANCE'
                AND NEW.lifecycle IN ('POSTED','REJECTED')) THEN
            RAISE EXCEPTION 'proc_receipts lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    IF NEW.decided_at IS NOT NULL THEN
        IF NEW.lifecycle NOT IN ('POSTED','REJECTED') THEN
            RAISE EXCEPTION 'proc_receipts decision stamps require a decided lifecycle';
        END IF;
        IF OLD.decided_at IS NOT NULL AND NEW.decided_at IS DISTINCT FROM OLD.decided_at THEN
            RAISE EXCEPTION 'proc_receipts decision stamps are write-once';
        END IF;
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'proc_receipts event_seq is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proc_receipts_guard ON proc_receipts;
CREATE TRIGGER proc_receipts_guard BEFORE UPDATE ON proc_receipts
    FOR EACH ROW EXECUTE FUNCTION proc_receipt_guard();

-- Append-only triggers on the journals.
DROP TRIGGER IF EXISTS proc_budget_events_append ON proc_budget_events;
CREATE TRIGGER proc_budget_events_append BEFORE UPDATE OR DELETE ON proc_budget_events
    FOR EACH ROW EXECUTE FUNCTION proc_append_only();

DROP TRIGGER IF EXISTS proc_requisition_events_append ON proc_requisition_events;
CREATE TRIGGER proc_requisition_events_append BEFORE UPDATE OR DELETE ON proc_requisition_events
    FOR EACH ROW EXECUTE FUNCTION proc_append_only();

DROP TRIGGER IF EXISTS proc_po_events_append ON proc_po_events;
CREATE TRIGGER proc_po_events_append BEFORE UPDATE OR DELETE ON proc_po_events
    FOR EACH ROW EXECUTE FUNCTION proc_append_only();

DROP TRIGGER IF EXISTS proc_receipt_events_append ON proc_receipt_events;
CREATE TRIGGER proc_receipt_events_append BEFORE UPDATE OR DELETE ON proc_receipt_events
    FOR EACH ROW EXECUTE FUNCTION proc_append_only();
