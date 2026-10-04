-- O01 — Employee expense approval and reimbursement tenant schema
-- (handoff §13.1). Six owned tables: expense_claims (the intake/
-- approval aggregate) + expense_claim_lines + expense_claim_receipts
-- (media-linked receipts) + expense_policy_profiles/expense_policy_rates
-- (versioned effective-dated rate configuration) +
-- expense_card_clearings (claim→corporate-card payable linkage) +
-- expense_claim_events (append-only journal). Mirrors
-- finance/payables' DDL conventions: VARCHAR+CHECK column vocab, same
-- named guard functions (same body, renamed expense_*), all statements
-- idempotent.

-- ---------------------------------------------------------------------
-- expense_policy_profiles — versioned rate configuration (one ACTIVE
-- profile per entity; activation retires the others in-tx).
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS expense_policy_profiles (
    profile_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    name VARCHAR(127) NOT NULL,
    revision INTEGER NOT NULL,
    status VARCHAR(10) NOT NULL DEFAULT 'DRAFT',
    description TEXT,
    activated_at TIMESTAMPTZ,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, name, revision),
    CHECK (revision > 0),
    CHECK (status IN ('DRAFT','ACTIVE','RETIRED')),
    CHECK (status <> 'ACTIVE' OR activated_at IS NOT NULL),
    CHECK (row_version > 0)
);
-- One ACTIVE profile per entity — rate resolution is unambiguous.
CREATE UNIQUE INDEX IF NOT EXISTS idx_expense_policy_profiles_active
    ON expense_policy_profiles (entity_id) WHERE status = 'ACTIVE';
CREATE INDEX IF NOT EXISTS idx_expense_policy_profiles_name
    ON expense_policy_profiles (entity_id, name);

-- ---------------------------------------------------------------------
-- expense_policy_rates — mileage/per-diem rates inside a profile
-- revision. Effective windows are half-open [from, to); category NULL
-- is the catch-all the category-specific row overrides.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS expense_policy_rates (
    rate_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    profile_id UUID NOT NULL REFERENCES expense_policy_profiles (profile_id),
    rate_kind VARCHAR(10) NOT NULL,
    category VARCHAR(127),
    currency VARCHAR(3) NOT NULL,
    rate NUMERIC(28,4) NOT NULL,
    unit VARCHAR(16) NOT NULL,
    effective_from DATE NOT NULL,
    effective_to DATE,
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (profile_id, rate_kind, category, effective_from),
    CHECK (rate_kind IN ('MILEAGE','PER_DIEM')),
    CHECK (rate > 0),
    CHECK (effective_to IS NULL OR effective_to > effective_from),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_expense_policy_rates_lookup
    ON expense_policy_rates (entity_id, profile_id, rate_kind, effective_from);

-- ---------------------------------------------------------------------
-- expense_claims — the claim/report aggregate
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS expense_claims (
    claim_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    -- The employee/payee party the personal-paid lines reimburse.
    employee_party_id UUID NOT NULL REFERENCES parties (party_id),
    book_id UUID NOT NULL REFERENCES books (id),
    claim_reference VARCHAR(127) NOT NULL,
    claim_ref_norm VARCHAR(127) NOT NULL,
    -- Slot in the (employee, claim_ref_norm) group — 0 first claim.
    ref_serial INTEGER NOT NULL DEFAULT 0,
    report_date DATE NOT NULL,
    received_channel VARCHAR(16) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    -- The corporate-card program party (VENDOR-roled) card-paid lines
    -- issue to — required iff a COMPANY_CARD line exists.
    card_party_id UUID REFERENCES parties (party_id),
    -- Payee pin: beneficiary detail revision observed at registration.
    beneficiary_id UUID,
    beneficiary_revision BIGINT,
    memo TEXT,
    -- Frozen intake totals (lines are immutable post-registration).
    line_count INTEGER NOT NULL,
    personal_total NUMERIC(28,4) NOT NULL,
    card_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    mileage_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    -- The P10 policy decision recorded at submit.
    policy_set_name VARCHAR(127),
    policy_decision_id UUID,
    policy_outcome VARCHAR(16),
    policy_revision VARCHAR(127),
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'DRAFT',
    duplicate_state VARCHAR(10) NOT NULL DEFAULT 'NONE',
    duplicate_work_item_id UUID,
    duplicate_of_claim_id UUID,
    -- The bound P10 approval for expenses.claim.post.
    approval_id UUID,
    planned_accounting_date DATE,
    request_nonce BIGINT NOT NULL DEFAULT 1,
    -- Submit stamps: the C02 BILL drafts the approval binds.
    employee_header_id UUID REFERENCES commercial_headers_v2 (header_id),
    card_header_id UUID REFERENCES commercial_headers_v2 (header_id),
    -- Post stamps — write-once.
    employee_document_number VARCHAR(63),
    card_document_number VARCHAR(63),
    employee_journal_id UUID,
    card_journal_id UUID,
    -- The reimbursable payable (ap_open_items, employee party).
    employee_open_item_id UUID,
    -- The corporate-card payable (ap_open_items, card program party).
    card_open_item_id UUID,
    -- Converged reimbursement axis (expenses.claim.sync).
    reimbursed_total NUMERIC(28,4) NOT NULL DEFAULT 0,
    reimbursement_state VARCHAR(10) NOT NULL DEFAULT 'NONE',
    reimbursed_at TIMESTAMPTZ,
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, employee_party_id, claim_ref_norm, ref_serial),
    UNIQUE (entity_id, employee_header_id),
    UNIQUE (entity_id, card_header_id),
    CHECK (lifecycle IN ('DRAFT','SUBMITTED','APPROVED','REJECTED',
                         'POSTED','VOIDED','CANCELLED','DUPLICATE')),
    CHECK (duplicate_state IN ('NONE','SUSPECT','OVERRIDDEN','CONFIRMED')),
    CHECK (reimbursement_state IN ('NONE','PARTIAL','FULL')),
    CHECK (received_channel IN ('API','EMAIL','SCAN','BATCH_IMPORT','EDI','PORTAL')),
    CHECK (line_count > 0),
    CHECK (personal_total >= 0 AND card_total >= 0 AND mileage_total >= 0),
    CHECK (card_total > 0 OR card_party_id IS NULL),
    CHECK (ref_serial >= 0),
    CHECK (request_nonce > 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0),
    CHECK (claim_ref_norm = upper(trim(claim_reference))),
    CHECK (length(claim_ref_norm) > 0),
    -- An employee payable exists exactly when personal total posted.
    CHECK (lifecycle <> 'POSTED' OR personal_total = 0
           OR employee_open_item_id IS NOT NULL),
    CHECK (lifecycle <> 'POSTED' OR card_total = 0
           OR card_open_item_id IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_expense_claims_employee
    ON expense_claims (entity_id, employee_party_id);
CREATE INDEX IF NOT EXISTS idx_expense_claims_lifecycle
    ON expense_claims (entity_id, lifecycle);
CREATE INDEX IF NOT EXISTS idx_expense_claims_ref
    ON expense_claims (entity_id, employee_party_id, claim_ref_norm);
CREATE UNIQUE INDEX IF NOT EXISTS idx_expense_claims_approval
    ON expense_claims (approval_id) WHERE approval_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_expense_claims_employee_item
    ON expense_claims (employee_open_item_id) WHERE employee_open_item_id IS NOT NULL;

-- ---------------------------------------------------------------------
-- expense_claim_lines — immutable line set (edits = cancel + re-claim)
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS expense_claim_lines (
    line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    claim_id UUID NOT NULL REFERENCES expense_claims (claim_id),
    ordinal INTEGER NOT NULL,
    description TEXT NOT NULL,
    expense_date DATE NOT NULL,
    -- Caller-declared spend category token; not a fabricated taxonomy.
    category VARCHAR(127) NOT NULL,
    paid_by VARCHAR(12) NOT NULL,
    -- Gross amount on the receipt (computed for rated lines).
    amount NUMERIC(28,4) NOT NULL,
    -- Measured quantity for rate-computed lines (km / days).
    quantity NUMERIC(28,4),
    -- The configured rate this amount was computed from.
    rate_id UUID REFERENCES expense_policy_rates (rate_id),
    account_id UUID REFERENCES chart_of_accounts (id),
    tax_code VARCHAR(63),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (claim_id, ordinal),
    CHECK (ordinal > 0),
    CHECK (paid_by IN ('PERSONAL','COMPANY_CARD')),
    CHECK (amount >= 0),
    CHECK (quantity IS NULL OR quantity > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_expense_claim_lines_claim
    ON expense_claim_lines (claim_id, ordinal);
CREATE INDEX IF NOT EXISTS idx_expense_claim_lines_paidby
    ON expense_claim_lines (entity_id, paid_by);

-- ---------------------------------------------------------------------
-- expense_claim_receipts — media-linked receipts; the checksum and the
-- vendor receipt number are the cross-claim duplicate-detection axes.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS expense_claim_receipts (
    receipt_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    claim_id UUID NOT NULL REFERENCES expense_claims (claim_id),
    line_id UUID REFERENCES expense_claim_lines (line_id),
    -- The P09 evidence object for the media-backed receipt.
    evidence_id UUID,
    -- The vault media object the receipt bytes live under.
    media_object_id UUID,
    checksum_sha256 VARCHAR(64),
    receipt_number VARCHAR(127),
    issued_date DATE,
    amount NUMERIC(28,4),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (amount IS NULL OR amount >= 0),
    CHECK (checksum_sha256 IS NOT NULL OR receipt_number IS NOT NULL
           OR media_object_id IS NOT NULL OR evidence_id IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_expense_receipts_claim
    ON expense_claim_receipts (claim_id);
-- Duplicate-detection probes.
CREATE INDEX IF NOT EXISTS idx_expense_receipts_checksum
    ON expense_claim_receipts (entity_id, checksum_sha256)
    WHERE checksum_sha256 IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_expense_receipts_number
    ON expense_claim_receipts (entity_id, receipt_number)
    WHERE receipt_number IS NOT NULL;

-- ---------------------------------------------------------------------
-- expense_card_clearings — binds a claim's company-paid total to the
-- card-program payable; converges CLEARED when that payable settles.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS expense_card_clearings (
    clearing_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    claim_id UUID NOT NULL REFERENCES expense_claims (claim_id),
    card_party_id UUID NOT NULL REFERENCES parties (party_id),
    card_header_id UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    card_open_item_id UUID NOT NULL REFERENCES ap_open_items (open_item_id),
    card_journal_id UUID NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    state VARCHAR(12) NOT NULL DEFAULT 'OUTSTANDING',
    cleared_payment_id UUID,
    cleared_command_id UUID,
    cleared_at TIMESTAMPTZ,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (claim_id),
    CHECK (amount > 0),
    CHECK (state IN ('OUTSTANDING','CLEARED','ABSORBED')),
    CHECK (state = 'OUTSTANDING' OR cleared_command_id IS NOT NULL),
    CHECK (state <> 'CLEARED' OR cleared_at IS NOT NULL),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_expense_clearings_state
    ON expense_card_clearings (entity_id, state);
CREATE INDEX IF NOT EXISTS idx_expense_clearings_item
    ON expense_card_clearings (card_open_item_id);

-- ---------------------------------------------------------------------
-- expense_claim_events — the claim's ordered lifecycle journal
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS expense_claim_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    claim_id UUID NOT NULL REFERENCES expense_claims (claim_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (claim_id, seq),
    CHECK (kind IN ('REGISTERED','DUPLICATE_FLAGGED','DUPLICATE_RESOLVED',
                    'POLICY_DENIED','SUBMITTED','APPROVED','REJECTED',
                    'POSTED','VOIDED','CANCELLED','REIMBURSEMENT_SYNCED',
                    'CARD_CLEARED')),
    CHECK (seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_expense_claim_events_claim
    ON expense_claim_events (claim_id, seq);

-- ---------------------------------------------------------------------
-- Guard triggers (named-guard convention from the sibling lanes):
-- append-only journals, write-once origin facts, lane-driven columns,
-- lifecycle whitelists, forward-only versions.
-- ---------------------------------------------------------------------

-- Append-only enforcement for the claim event journal.
CREATE OR REPLACE FUNCTION expense_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'expense journal tables are append-only';
END;
$$ LANGUAGE plpgsql;

-- Claim guard: origin facts and totals write-once; lifecycle moves only
-- along the declared edges; the duplicate + reimbursement axes move only
-- through the lane's typed commands; forward-only version.
CREATE OR REPLACE FUNCTION expense_claim_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'expense_claims row_version must advance by exactly 1';
    END IF;
    -- Origin facts + frozen totals are write-once.
    IF NEW.employee_party_id <> OLD.employee_party_id
        OR NEW.book_id <> OLD.book_id
        OR NEW.claim_ref_norm <> OLD.claim_ref_norm
        OR NEW.ref_serial <> OLD.ref_serial
        OR NEW.report_date <> OLD.report_date
        OR NEW.received_channel <> OLD.received_channel
        OR NEW.currency <> OLD.currency
        OR NEW.card_party_id IS DISTINCT FROM OLD.card_party_id
        OR NEW.beneficiary_id IS DISTINCT FROM OLD.beneficiary_id
        OR NEW.beneficiary_revision IS DISTINCT FROM OLD.beneficiary_revision
        OR NEW.line_count <> OLD.line_count
        OR NEW.personal_total <> OLD.personal_total
        OR NEW.card_total <> OLD.card_total
        OR NEW.mileage_total <> OLD.mileage_total
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'expense_claims origin facts are write-once';
    END IF;
    -- Lifecycle transitions — terminal states never leave.
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'DRAFT'     AND NEW.lifecycle IN ('SUBMITTED','CANCELLED','DUPLICATE'))
         OR (OLD.lifecycle = 'SUBMITTED' AND NEW.lifecycle IN ('APPROVED','REJECTED','CANCELLED','DUPLICATE'))
         OR (OLD.lifecycle = 'REJECTED'  AND NEW.lifecycle IN ('SUBMITTED','DUPLICATE','CANCELLED'))
         OR (OLD.lifecycle = 'APPROVED'  AND NEW.lifecycle IN ('POSTED','CANCELLED','DUPLICATE'))
         OR (OLD.lifecycle = 'POSTED'    AND NEW.lifecycle = 'VOIDED')
        ) THEN
            RAISE EXCEPTION 'expense_claims lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    -- Submit stamps (the bound drafts) write once, only leaving DRAFT.
    IF OLD.employee_header_id IS NOT NULL
        AND NEW.employee_header_id IS DISTINCT FROM OLD.employee_header_id THEN
        RAISE EXCEPTION 'expense_claims employee_header_id is write-once';
    END IF;
    IF OLD.card_header_id IS NOT NULL
        AND NEW.card_header_id IS DISTINCT FROM OLD.card_header_id THEN
        RAISE EXCEPTION 'expense_claims card_header_id is write-once';
    END IF;
    -- Post stamps write only on the POSTED edge and never change after.
    IF NEW.lifecycle <> 'POSTED' AND NEW.lifecycle <> 'VOIDED' THEN
        IF NEW.employee_document_number IS NOT NULL
            OR NEW.card_document_number IS NOT NULL
            OR NEW.employee_journal_id IS NOT NULL OR NEW.card_journal_id IS NOT NULL
            OR NEW.employee_open_item_id IS NOT NULL OR NEW.card_open_item_id IS NOT NULL THEN
            RAISE EXCEPTION 'expense_claims post stamps require the POSTED lifecycle';
        END IF;
    END IF;
    IF OLD.lifecycle IN ('POSTED','VOIDED') THEN
        IF OLD.employee_document_number IS DISTINCT FROM NEW.employee_document_number
            OR OLD.card_document_number IS DISTINCT FROM NEW.card_document_number
            OR OLD.employee_journal_id IS DISTINCT FROM NEW.employee_journal_id
            OR OLD.card_journal_id IS DISTINCT FROM NEW.card_journal_id
            OR OLD.employee_open_item_id IS DISTINCT FROM NEW.employee_open_item_id
            OR OLD.card_open_item_id IS DISTINCT FROM NEW.card_open_item_id THEN
            RAISE EXCEPTION 'expense_claims post stamps are write-once';
        END IF;
    END IF;
    -- event_seq is monotonic, +1 per event appended.
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'expense_claims event_seq is monotonic';
    END IF;
    -- The duplicate axis only moves through the lane's typed commands:
    -- NONE -> SUSPECT on a fuzzy flag; SUSPECT -> OVERRIDDEN or
    -- CONFIRMED on review. An OVERRIDDEN row stays reviewable — a
    -- reviewer may still CONFIRM it (the override was wrong).
    IF NEW.duplicate_state <> OLD.duplicate_state THEN
        IF NOT (
            (OLD.duplicate_state = 'NONE'       AND NEW.duplicate_state = 'SUSPECT')
         OR (OLD.duplicate_state = 'SUSPECT'    AND NEW.duplicate_state IN ('OVERRIDDEN','CONFIRMED'))
         OR (OLD.duplicate_state = 'OVERRIDDEN' AND NEW.duplicate_state = 'CONFIRMED')
        ) THEN
            RAISE EXCEPTION 'expense_claims duplicate_state transition % -> % is not permitted',
                OLD.duplicate_state, NEW.duplicate_state;
        END IF;
    END IF;
    -- A CONFIRMED duplicate is always terminal-DUPLICATE.
    IF NEW.duplicate_state = 'CONFIRMED' AND NEW.lifecycle <> 'DUPLICATE' THEN
        RAISE EXCEPTION 'expense_claims CONFIRMED duplicates terminate as DUPLICATE';
    END IF;
    -- Reimbursement converges only forward: NONE -> PARTIAL -> FULL.
    IF NEW.reimbursement_state <> OLD.reimbursement_state THEN
        IF NOT (
            (OLD.reimbursement_state = 'NONE'    AND NEW.reimbursement_state IN ('PARTIAL','FULL'))
         OR (OLD.reimbursement_state = 'PARTIAL' AND NEW.reimbursement_state = 'FULL')
        ) THEN
            RAISE EXCEPTION 'expense_claims reimbursement_state transition % -> % is not permitted',
                OLD.reimbursement_state, NEW.reimbursement_state;
        END IF;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS expense_claims_guard ON expense_claims;
CREATE TRIGGER expense_claims_guard BEFORE UPDATE ON expense_claims
    FOR EACH ROW EXECUTE FUNCTION expense_claim_guard();

-- Clearing guard: ids + amount write-once; state only moves through the
-- lane's convergence commands.
CREATE OR REPLACE FUNCTION expense_clearing_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'expense_card_clearings row_version must advance by exactly 1';
    END IF;
    IF NEW.claim_id <> OLD.claim_id
        OR NEW.card_party_id <> OLD.card_party_id
        OR NEW.card_header_id <> OLD.card_header_id
        OR NEW.card_open_item_id <> OLD.card_open_item_id
        OR NEW.amount <> OLD.amount
        OR NEW.currency <> OLD.currency
        OR NEW.created_command_id <> OLD.created_command_id THEN
        RAISE EXCEPTION 'expense_card_clearings origin facts are write-once';
    END IF;
    IF NEW.state <> OLD.state THEN
        IF NOT (
            (OLD.state = 'OUTSTANDING' AND NEW.state IN ('CLEARED','ABSORBED'))
        ) THEN
            RAISE EXCEPTION 'expense_card_clearings state transition % -> % is not permitted',
                OLD.state, NEW.state;
        END IF;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS expense_clearings_guard ON expense_card_clearings;
CREATE TRIGGER expense_clearings_guard BEFORE UPDATE ON expense_card_clearings
    FOR EACH ROW EXECUTE FUNCTION expense_clearing_guard();

-- Profile guard: status moves DRAFT -> ACTIVE -> RETIRED only.
CREATE OR REPLACE FUNCTION expense_profile_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'expense_policy_profiles row_version must advance by exactly 1';
    END IF;
    IF NEW.name <> OLD.name OR NEW.revision <> OLD.revision
        OR NEW.entity_id <> OLD.entity_id THEN
        RAISE EXCEPTION 'expense_policy_profiles identity is write-once';
    END IF;
    IF NEW.status <> OLD.status THEN
        IF NOT (
            (OLD.status = 'DRAFT' AND NEW.status IN ('ACTIVE','RETIRED'))
         OR (OLD.status = 'ACTIVE' AND NEW.status = 'RETIRED')
        ) THEN
            RAISE EXCEPTION 'expense_policy_profiles status transition % -> % is not permitted',
                OLD.status, NEW.status;
        END IF;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS expense_profiles_guard ON expense_policy_profiles;
CREATE TRIGGER expense_profiles_guard BEFORE UPDATE ON expense_policy_profiles
    FOR EACH ROW EXECUTE FUNCTION expense_profile_guard();

-- Lines are immutable post-registration (edits = cancel + re-claim).
CREATE OR REPLACE FUNCTION expense_line_guard() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'expense_claim_lines are immutable';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS expense_claim_lines_guard ON expense_claim_lines;
CREATE TRIGGER expense_claim_lines_guard BEFORE UPDATE OR DELETE ON expense_claim_lines
    FOR EACH ROW EXECUTE FUNCTION expense_line_guard();

DROP TRIGGER IF EXISTS expense_claim_events_append ON expense_claim_events;
CREATE TRIGGER expense_claim_events_append BEFORE UPDATE OR DELETE ON expense_claim_events
    FOR EACH ROW EXECUTE FUNCTION expense_append_only();
