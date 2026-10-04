-- O04 — Procurement/stock/bill two-way + three-way matching (tenant
-- schema, idempotent DDL).
--
-- The match ledger is the billed-quantity truth between the O02
-- commitment rails and the C04 payable: a bill line binds its PO line
-- and the posted receipt quantity that funds it. `proc_match_links`
-- carries one match per registered bill; `proc_match_lines` the
-- per-line binding with the declared-vs-billed variance facts;
-- `proc_match_consumptions` the receipt-line-level consumption rows a
-- racing second bill can never double-take; `proc_match_events` the
-- append-only audit journal (inside-tolerance audited passes, parked
-- tolerance breaches, approver resolutions); `proc_match_policies`
-- the versioned tolerance policy (`policy:manage`).
--
-- Conventions mirror the sibling lanes: VARCHAR+CHECK vocab, money
-- NUMERIC(28,4), quantities NUMERIC(28,8), percents NUMERIC(9,6),
-- deterministic UUID identities, `IF NOT EXISTS`/`OR REPLACE`
-- idempotence, named guard functions, append-only journals. No
-- CREATE INDEX CONCURRENTLY.

CREATE TABLE IF NOT EXISTS proc_match_policies (
    policy_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    -- '00000000-0000-0000-0000-000000000000' = entity-wide policy.
    book_id UUID NOT NULL DEFAULT '00000000-0000-0000-0000-000000000000',
    revision BIGINT NOT NULL,
    status VARCHAR(10) NOT NULL,
    price_tolerance_pct NUMERIC(9,6) NOT NULL,
    qty_tolerance_pct NUMERIC(9,6) NOT NULL,
    created_command_id UUID NOT NULL,
    created_by_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, book_id, revision),
    CHECK (status IN ('ACTIVE','SUPERSEDED')),
    CHECK (price_tolerance_pct >= 0 AND qty_tolerance_pct >= 0),
    CHECK (revision > 0),
    CHECK (row_version > 0)
);
-- One ACTIVE policy per (entity, book scope).
CREATE UNIQUE INDEX IF NOT EXISTS proc_match_policies_one_active
    ON proc_match_policies (entity_id, book_id) WHERE status = 'ACTIVE';

CREATE TABLE IF NOT EXISTS proc_match_links (
    match_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    -- The C04 bill this match binds — one match per bill, ever.
    bill_id UUID NOT NULL REFERENCES ap_bills (bill_id),
    header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    book_id UUID,
    status VARCHAR(20) NOT NULL,
    work_item_id UUID,
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    decided_command_id UUID,
    decided_by_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, bill_id),
    CHECK (status IN ('PENDING_TOLERANCE','APPLIED','REJECTED')),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proc_match_links_entity
    ON proc_match_links (entity_id, status);

CREATE TABLE IF NOT EXISTS proc_match_lines (
    match_line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    match_id UUID NOT NULL REFERENCES proc_match_links (match_id),
    -- The commercial document line on the bill.
    bill_line_id UUID NOT NULL REFERENCES commercial_lines_v2 (line_id),
    po_id UUID NOT NULL REFERENCES proc_purchase_orders (po_id),
    po_line_id UUID NOT NULL REFERENCES proc_po_lines (po_line_id),
    seq INTEGER NOT NULL,
    mode VARCHAR(10) NOT NULL,
    -- The invoice's claimed quantity and the quantity actually funded
    -- by posted receipts (billed_qty = Σ consumptions of this line).
    declared_qty NUMERIC(28,8) NOT NULL,
    billed_qty NUMERIC(28,8) NOT NULL,
    qty_variance NUMERIC(28,8) NOT NULL DEFAULT 0,
    qty_variance_pct NUMERIC(9,6) NOT NULL DEFAULT 0,
    po_unit_price NUMERIC(28,8) NOT NULL,
    bill_unit_price NUMERIC(28,8) NOT NULL,
    price_variance NUMERIC(28,8) NOT NULL DEFAULT 0,
    price_variance_pct NUMERIC(9,6) NOT NULL DEFAULT 0,
    -- billed_qty × po price / × bill price (money-rounded, 4dp).
    po_basis_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    bill_basis_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    tolerance_state VARCHAR(10) NOT NULL,
    -- The consumption plan recorded at apply time (audit + the
    -- re-derivation basis for an approver's resolution).
    proposed_allocations JSONB,
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, bill_line_id),
    UNIQUE (match_id, seq),
    CHECK (mode IN ('TWO_WAY','THREE_WAY')),
    CHECK (tolerance_state IN ('WITHIN','BREACH')),
    CHECK (declared_qty > 0),
    CHECK (billed_qty >= 0),
    CHECK (po_basis_amount >= 0 AND bill_basis_amount >= 0),
    CHECK (seq > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proc_match_lines_match
    ON proc_match_lines (match_id, seq);
CREATE INDEX IF NOT EXISTS idx_proc_match_lines_po_line
    ON proc_match_lines (po_line_id);

CREATE TABLE IF NOT EXISTS proc_match_consumptions (
    consumption_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    match_id UUID NOT NULL REFERENCES proc_match_links (match_id),
    match_line_id UUID NOT NULL REFERENCES proc_match_lines (match_line_id),
    receipt_line_id UUID NOT NULL REFERENCES proc_receipt_lines (receipt_line_id),
    po_line_id UUID NOT NULL REFERENCES proc_po_lines (po_line_id),
    seq INTEGER NOT NULL,
    qty NUMERIC(28,8) NOT NULL,
    -- The PO-commitment unit price the receipt carried.
    unit_price NUMERIC(28,8) NOT NULL,
    -- qty × unit_price at commitment basis (the GRNI relief leg).
    receipt_value NUMERIC(28,4) NOT NULL,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, match_line_id, receipt_line_id),
    UNIQUE (match_id, seq),
    CHECK (qty > 0),
    CHECK (receipt_value >= 0),
    CHECK (seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_proc_match_cons_receipt_line
    ON proc_match_consumptions (receipt_line_id);
CREATE INDEX IF NOT EXISTS idx_proc_match_cons_po_line
    ON proc_match_consumptions (po_line_id);

CREATE TABLE IF NOT EXISTS proc_match_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    match_id UUID NOT NULL REFERENCES proc_match_links (match_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (match_id, seq),
    CHECK (kind IN ('APPLIED','PARKED','RESOLVED_APPROVE','RESOLVED_REJECT')),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- Guard triggers (named-guard convention from the sibling lanes).
-- ---------------------------------------------------------------------

-- Append-only enforcement for the event journal and the consumption
-- ledger: consumption rows are facts once written (a voided/cancelled
-- bill does not un-consume — corrections land in the corrections lane).
CREATE OR REPLACE FUNCTION proc_match_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'proc_match journal tables are append-only';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proc_match_events_append ON proc_match_events;
CREATE TRIGGER proc_match_events_append BEFORE UPDATE OR DELETE ON proc_match_events
    FOR EACH ROW EXECUTE FUNCTION proc_match_append_only();

DROP TRIGGER IF EXISTS proc_match_consumptions_append ON proc_match_consumptions;
CREATE TRIGGER proc_match_consumptions_append BEFORE UPDATE OR DELETE ON proc_match_consumptions
    FOR EACH ROW EXECUTE FUNCTION proc_match_append_only();

-- Link guard: origin facts write-once; status only along
-- PENDING_TOLERANCE → APPLIED | REJECTED edges (terminal states never
-- leave); row_version advances exactly 1; event_seq monotonic.
CREATE OR REPLACE FUNCTION proc_match_link_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proc_match_links row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.bill_id <> OLD.bill_id
        OR NEW.header_id <> OLD.header_id
        OR NEW.book_id IS DISTINCT FROM OLD.book_id
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proc_match_links origin facts are write-once';
    END IF;
    IF NEW.status <> OLD.status THEN
        IF NOT (OLD.status = 'PENDING_TOLERANCE'
                AND NEW.status IN ('APPLIED','REJECTED')) THEN
            RAISE EXCEPTION 'proc_match_links status transition % -> % is not permitted',
                OLD.status, NEW.status;
        END IF;
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'proc_match_links event_seq is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proc_match_links_guard ON proc_match_links;
CREATE TRIGGER proc_match_links_guard BEFORE UPDATE ON proc_match_links
    FOR EACH ROW EXECUTE FUNCTION proc_match_link_guard();

-- Line guard: row_version advances exactly 1; the binding's origin
-- (match, bill line, PO line, mode, declared facts) is write-once —
-- the billed/variance figures may be re-derived once by an approver's
-- resolution, which is why they are not guarded here.
CREATE OR REPLACE FUNCTION proc_match_line_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proc_match_lines row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.match_id <> OLD.match_id
        OR NEW.bill_line_id <> OLD.bill_line_id
        OR NEW.po_id <> OLD.po_id
        OR NEW.po_line_id <> OLD.po_line_id
        OR NEW.seq <> OLD.seq
        OR NEW.mode <> OLD.mode
        OR NEW.declared_qty <> OLD.declared_qty
        OR NEW.po_unit_price <> OLD.po_unit_price
        OR NEW.bill_unit_price <> OLD.bill_unit_price THEN
        RAISE EXCEPTION 'proc_match_lines origin facts are write-once';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proc_match_lines_guard ON proc_match_lines;
CREATE TRIGGER proc_match_lines_guard BEFORE UPDATE ON proc_match_lines
    FOR EACH ROW EXECUTE FUNCTION proc_match_line_guard();
