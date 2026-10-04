-- C05 — Settlements tenant schema (§11.3/§11.4). Five owned tables:
-- payment_source_events (provider-source dedupe, append-only),
-- payment_records + payment_events (booked money events — receipts,
-- payments, refunds, chargebacks — and their append-only narrative),
-- payment_intents + payment_intent_events (the prepare/approve/release
-- contract bound to an exact intent digest). The lane owns the MONEY
-- side only — item balances stay in the C03/C04 ar_/ap_ tables, which
-- these records drive through typed in-transaction calls. Conventions
-- follow the sibling lanes: VARCHAR+CHECK column vocab, named guard
-- functions, all statements idempotent.

-- ---------------------------------------------------------------------
-- payment_source_events — provider-source domain dedupe (§11.4):
-- a stable external identity claims exactly one money event per entity,
-- independent of the caller's request key. material_digest compares the
-- money facts so a same-key/different-material retry conflicts loudly.
-- Append-only.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS payment_source_events (
    entity_id UUID NOT NULL,
    provider VARCHAR(63) NOT NULL,
    source_event_id VARCHAR(128) NOT NULL,
    material_digest VARCHAR(64) NOT NULL,
    payment_id UUID NOT NULL,
    claimed_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, provider, source_event_id)
);
CREATE INDEX IF NOT EXISTS idx_pse_payment ON payment_source_events (payment_id);

-- ---------------------------------------------------------------------
-- payment_records — one row per booked money event. The settlement it
-- funds lives in ar_/ap_settlement_sources; `settlement_id` is the
-- deterministic identity the apply path materializes. `unapplied_amount`
-- is re-derived from the settlement residual after every touch — the
-- stored figure is a projection, never an incremented counter.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS payment_records (
    payment_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    kind VARCHAR(12) NOT NULL,
    direction VARCHAR(3) NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    book_id UUID NOT NULL REFERENCES books (id),
    currency VARCHAR(3) NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    accounting_date DATE NOT NULL,
    -- The bank/clearing account the money moved through (the chart has
    -- no CASH/BANK role — callers declare it explicitly).
    funding_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    -- Caller-facing settlement reference; feeds the ar_/ap_ settlement
    -- source_ref for RECEIPT/PAYMENT kinds.
    source_ref VARCHAR(128) NOT NULL,
    channel VARCHAR(16) NOT NULL,
    provider VARCHAR(63),
    provider_event_id VARCHAR(128),
    -- The evidenced payment (bank slip, remittance advice) — a P09 object.
    evidence_id UUID,
    settlement_side VARCHAR(2) NOT NULL,
    settlement_id UUID NOT NULL,
    -- PAYMENT payee pin mirrored for reads (the ap settlement carries
    -- the enforced pin).
    beneficiary_id UUID,
    beneficiary_revision BIGINT,
    -- REFUND/CHARGEBACK → the original RECEIPT record.
    linked_payment_id UUID REFERENCES payment_records (payment_id),
    -- The intent that released this payment (sandbox connector).
    intent_id UUID,
    -- The money journal (posting.lane book_journals row).
    journal_id UUID REFERENCES book_journals (id),
    unapplied_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'RECORDED',
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, kind, source_ref),
    CHECK (kind IN ('RECEIPT','PAYMENT','REFUND','CHARGEBACK')),
    CHECK (direction IN ('IN','OUT')),
    CHECK (settlement_side IN ('AR','AP')),
    CHECK (channel IN ('MANUAL','API','BANK_IMPORT','PROVIDER','EDI','PORTAL','SANDBOX')),
    CHECK (lifecycle IN ('RECORDED','REVERSED')),
    CHECK (amount > 0),
    CHECK (unapplied_amount >= 0),
    CHECK (length(source_ref) > 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0),
    -- Per-kind shape: a RECEIPT brings money IN on the AR side; a PAYMENT
    -- sends money OUT on the AP side; REFUND/CHARGEBACK are money-OUT
    -- events on the AR side linked to the original RECEIPT.
    CHECK ((kind = 'RECEIPT'    AND direction = 'IN'  AND settlement_side = 'AR'
                               AND linked_payment_id IS NULL)
        OR (kind = 'PAYMENT'  AND direction = 'OUT' AND settlement_side = 'AP'
                               AND linked_payment_id IS NULL)
        OR (kind IN ('REFUND','CHARGEBACK')
                               AND direction = 'OUT' AND settlement_side = 'AR'
                               AND linked_payment_id IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_payments_party ON payment_records (entity_id, party_id);
CREATE INDEX IF NOT EXISTS idx_payments_settlement ON payment_records (settlement_id);
CREATE INDEX IF NOT EXISTS idx_payments_linked ON payment_records (linked_payment_id)
    WHERE linked_payment_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_payments_intent ON payment_records (intent_id)
    WHERE intent_id IS NOT NULL;

-- ---------------------------------------------------------------------
-- payment_events — append-only narrative per payment record.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS payment_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    payment_id UUID NOT NULL REFERENCES payment_records (payment_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(24) NOT NULL,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (payment_id, seq),
    CHECK (kind IN ('RECORDED','UNAPPLIED_APPLY','ALLOCATION_REVERSED',
                    'REFUNDED','CHARGEBACKED','DUPLICATE_FLAGGED')),
    CHECK (seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_payment_events_payment ON payment_events (payment_id, seq);

-- ---------------------------------------------------------------------
-- payment_intents — the execution-intent contract (§11.4). Material is
-- immutable once prepared; `intent_digest` is the sha256 of the
-- canonical material the approval binds, so a stale digest, an expired
-- or consumed approval, or a payee-detail move are all typed denials —
-- never a silent release.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS payment_intents (
    intent_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    party_id UUID NOT NULL REFERENCES parties (party_id),
    book_id UUID NOT NULL REFERENCES books (id),
    currency VARCHAR(3) NOT NULL,
    -- Payee pin frozen at prepare; re-verified at release.
    beneficiary_id UUID NOT NULL,
    beneficiary_revision BIGINT NOT NULL,
    funding_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    value_date DATE NOT NULL,
    connector VARCHAR(8) NOT NULL,
    -- Sorted [{open_item_id, amount}] allocation plan.
    targets JSONB NOT NULL,
    total NUMERIC(28,4) NOT NULL,
    intent_digest VARCHAR(64) NOT NULL,
    -- The bound payments.release approval.
    approval_id UUID,
    -- The staged external effect (APPROVED at approve).
    effect_id UUID,
    -- The recorded payment when released (sandbox).
    payment_id UUID,
    lifecycle VARCHAR(18) NOT NULL DEFAULT 'PREPARED',
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    CHECK (connector IN ('LIVE','SANDBOX')),
    CHECK (lifecycle IN ('PREPARED','APPROVED','REJECTED','RELEASED_SANDBOX',
                         'RELEASE_DISABLED','CANCELLED')),
    CHECK (total > 0),
    CHECK (length(intent_digest) = 64),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_payment_intents_party ON payment_intents (entity_id, party_id);
CREATE INDEX IF NOT EXISTS idx_payment_intents_lifecycle ON payment_intents (entity_id, lifecycle);
CREATE INDEX IF NOT EXISTS idx_payment_intents_digest ON payment_intents (entity_id, intent_digest);
CREATE UNIQUE INDEX IF NOT EXISTS idx_payment_intents_approval ON payment_intents (approval_id)
    WHERE approval_id IS NOT NULL;

-- ---------------------------------------------------------------------
-- payment_intent_events — append-only narrative per intent.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS payment_intent_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    intent_id UUID NOT NULL REFERENCES payment_intents (intent_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (intent_id, seq),
    CHECK (kind IN ('PREPARED','APPROVED','REJECTED','RELEASED_SANDBOX',
                    'RELEASE_DISABLED','CANCELLED')),
    CHECK (seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_payment_intent_events_intent
    ON payment_intent_events (intent_id, seq);

-- ---------------------------------------------------------------------
-- Guards — event/dedupe tables are append-only; record + intent rows
-- enforce write-once origin facts and lifecycle edges.
-- ---------------------------------------------------------------------
CREATE OR REPLACE FUNCTION st_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'settlements event tables are append-only';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION st_payment_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'payment_records row_version must advance by exactly 1';
    END IF;
    -- Origin facts are write-once.
    IF NEW.payment_id <> OLD.payment_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.kind <> OLD.kind
        OR NEW.direction <> OLD.direction
        OR NEW.party_id <> OLD.party_id
        OR NEW.book_id <> OLD.book_id
        OR NEW.currency <> OLD.currency
        OR NEW.amount <> OLD.amount
        OR NEW.accounting_date <> OLD.accounting_date
        OR NEW.funding_account_id <> OLD.funding_account_id
        OR NEW.source_ref <> OLD.source_ref
        OR NEW.channel <> OLD.channel
        OR NEW.provider IS DISTINCT FROM OLD.provider
        OR NEW.provider_event_id IS DISTINCT FROM OLD.provider_event_id
        OR NEW.evidence_id IS DISTINCT FROM OLD.evidence_id
        OR NEW.settlement_side <> OLD.settlement_side
        OR NEW.settlement_id <> OLD.settlement_id
        OR NEW.beneficiary_id IS DISTINCT FROM OLD.beneficiary_id
        OR NEW.beneficiary_revision IS DISTINCT FROM OLD.beneficiary_revision
        OR NEW.linked_payment_id IS DISTINCT FROM OLD.linked_payment_id
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'payment_records origin facts are write-once';
    END IF;
    -- Lifecycle edges: RECORDED → REVERSED (reserved for C06) only.
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (OLD.lifecycle = 'RECORDED' AND NEW.lifecycle = 'REVERSED') THEN
            RAISE EXCEPTION 'payment_records lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    -- The money journal stamps write-once.
    IF OLD.journal_id IS NOT NULL AND NEW.journal_id <> OLD.journal_id THEN
        RAISE EXCEPTION 'payment_records journal_id is write-once';
    END IF;
    -- The intent back-reference stamps write-once (release links the
    -- booked payment to its intent after the money event exists).
    IF OLD.intent_id IS NOT NULL AND NEW.intent_id IS DISTINCT FROM OLD.intent_id THEN
        RAISE EXCEPTION 'payment_records intent_id is write-once';
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'payment_records event_seq is monotonic';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS payment_records_guard ON payment_records;
CREATE TRIGGER payment_records_guard BEFORE UPDATE ON payment_records
    FOR EACH ROW EXECUTE FUNCTION st_payment_guard();

CREATE OR REPLACE FUNCTION st_intent_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'payment_intents row_version must advance by exactly 1';
    END IF;
    -- Material is write-once: the approved digest must never drift.
    IF NEW.intent_id <> OLD.intent_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.party_id <> OLD.party_id
        OR NEW.book_id <> OLD.book_id
        OR NEW.currency <> OLD.currency
        OR NEW.beneficiary_id <> OLD.beneficiary_id
        OR NEW.beneficiary_revision <> OLD.beneficiary_revision
        OR NEW.funding_account_id <> OLD.funding_account_id
        OR NEW.value_date <> OLD.value_date
        OR NEW.connector <> OLD.connector
        OR NEW.targets <> OLD.targets
        OR NEW.total <> OLD.total
        OR NEW.intent_digest <> OLD.intent_digest
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'payment_intents material is write-once';
    END IF;
    -- Lifecycle edges.
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'PREPARED' AND NEW.lifecycle IN
                ('APPROVED','REJECTED','CANCELLED'))
         OR (OLD.lifecycle = 'APPROVED' AND NEW.lifecycle IN
                ('RELEASED_SANDBOX','RELEASE_DISABLED','CANCELLED'))
            ) THEN
            RAISE EXCEPTION 'payment_intents lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    -- Stamps write-once once set.
    IF OLD.approval_id IS NOT NULL AND NEW.approval_id <> OLD.approval_id THEN
        RAISE EXCEPTION 'payment_intents approval_id is write-once';
    END IF;
    IF OLD.effect_id IS NOT NULL AND NEW.effect_id <> OLD.effect_id THEN
        RAISE EXCEPTION 'payment_intents effect_id is write-once';
    END IF;
    IF OLD.payment_id IS NOT NULL AND NEW.payment_id <> OLD.payment_id THEN
        RAISE EXCEPTION 'payment_intents payment_id is write-once';
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'payment_intents event_seq is monotonic';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS payment_intents_guard ON payment_intents;
CREATE TRIGGER payment_intents_guard BEFORE UPDATE ON payment_intents
    FOR EACH ROW EXECUTE FUNCTION st_intent_guard();

-- Append-only: no UPDATE/DELETE on the three event/dedupe tables.
DROP TRIGGER IF EXISTS payment_source_events_append_only ON payment_source_events;
CREATE TRIGGER payment_source_events_append_only BEFORE UPDATE OR DELETE
    ON payment_source_events FOR EACH ROW EXECUTE FUNCTION st_append_only();
DROP TRIGGER IF EXISTS payment_events_append_only ON payment_events;
CREATE TRIGGER payment_events_append_only BEFORE UPDATE OR DELETE
    ON payment_events FOR EACH ROW EXECUTE FUNCTION st_append_only();
DROP TRIGGER IF EXISTS payment_intent_events_append_only ON payment_intent_events;
CREATE TRIGGER payment_intent_events_append_only BEFORE UPDATE OR DELETE
    ON payment_intent_events FOR EACH ROW EXECUTE FUNCTION st_append_only();
