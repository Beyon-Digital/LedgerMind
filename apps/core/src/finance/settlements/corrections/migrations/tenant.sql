-- C06 tenant DDL — settlement corrections lane.
--
-- Two concerns:
--   1. `settlement_corrections` — the append-only registry of reversal /
--      correction / unwind facts linking an original money event (or a
--      voided note's settlement) to the compensating facts.
--   2. Check-constraint widenings on C05's `payment_records` /
--      `payment_events` so the corrections vocabulary is accepted:
--      * payment_events gains `REVERSED` + `CORRECTED` (appended facts on
--        a reversed record — a reversal narrates on the original).
--      * payment_records' per-kind shape check gains the AP vendor
--        refund: `REFUND` rows may also be `IN`/`AP` — money a vendor
--        returns, linked to the original payment.
--
-- Idempotent: DO-blocks discover C05's unnamed check constraints by
-- definition text (never guessing a name) and replace them with the
-- widened named C06 versions. Re-running is a no-op.

-- ---------------------------------------------------------------------------
-- 1. settlement_corrections — the correction registry
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS settlement_corrections (
    correction_id          UUID PRIMARY KEY,
    entity_id              UUID NOT NULL,
    kind                   VARCHAR(20) NOT NULL,
    -- RECEIPT/PAYMENT record the correction unwound (null on note unwinds).
    original_payment_id    UUID,
    -- The corrected replacement record (CORRECTION rows only).
    corrected_payment_id   UUID,
    -- Settlement source the correction touched.
    settlement_id          UUID,
    -- Non-payment subject ref (e.g. a voided note's header id).
    subject_ref            VARCHAR(100),
    -- Compensating money journal (whole-reversal mirror).
    journal_id             UUID,
    -- Money the correction moved back to funding / re-declared.
    amount_moved           NUMERIC(28,4) NOT NULL,
    currency               VARCHAR(3) NOT NULL,
    reason                 VARCHAR(500) NOT NULL DEFAULT '',
    evidence_id            UUID,
    command_id             UUID NOT NULL,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    CHECK (kind IN ('REVERSAL','CORRECTION','UNWIND')),
    CHECK (amount_moved >= 0)
);

CREATE INDEX IF NOT EXISTS idx_settlement_corrections_payment
    ON settlement_corrections (entity_id, original_payment_id);
CREATE INDEX IF NOT EXISTS idx_settlement_corrections_settlement
    ON settlement_corrections (entity_id, settlement_id);

-- Append-only: no UPDATE/DELETE on the registry.
CREATE OR REPLACE FUNCTION sc_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'settlement_corrections is append-only; corrections compose as new facts';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS settlement_corrections_append_only ON settlement_corrections;
CREATE TRIGGER settlement_corrections_append_only
    BEFORE UPDATE OR DELETE ON settlement_corrections
    FOR EACH ROW EXECUTE FUNCTION sc_append_only();

-- ---------------------------------------------------------------------------
-- 2. widen payment_records' per-kind shape CHECK for the AP vendor refund
--    (REFUND may also be IN/AP linked — money returned by the vendor).
-- ---------------------------------------------------------------------------

DO $$
DECLARE
    con RECORD;
BEGIN
    FOR con IN
        SELECT conname FROM pg_constraint
        WHERE conrelid = 'payment_records'::regclass
          AND contype = 'c'
          AND pg_get_constraintdef(oid) ILIKE '%linked_payment_id%'
          AND conname NOT LIKE 'c06_%'
    LOOP
        EXECUTE format('ALTER TABLE payment_records DROP CONSTRAINT %I', con.conname);
    END LOOP;
END $$;

ALTER TABLE payment_records
    DROP CONSTRAINT IF EXISTS c06_payment_shape;

ALTER TABLE payment_records
    ADD CONSTRAINT c06_payment_shape CHECK (
        (kind = 'RECEIPT'   AND direction = 'IN'  AND settlement_side = 'AR' AND linked_payment_id IS NULL)
     OR (kind = 'PAYMENT'   AND direction = 'OUT' AND settlement_side = 'AP' AND linked_payment_id IS NULL)
     OR (kind IN ('REFUND','CHARGEBACK') AND direction = 'OUT' AND settlement_side = 'AR'
            AND linked_payment_id IS NOT NULL)
     OR (kind = 'REFUND'    AND direction = 'IN'  AND settlement_side = 'AP'
            AND linked_payment_id IS NOT NULL)
    );

-- ---------------------------------------------------------------------------
-- 3. widen payment_events' kind CHECK with the corrections vocabulary.
-- ---------------------------------------------------------------------------

DO $$
DECLARE
    con RECORD;
BEGIN
    FOR con IN
        SELECT conname FROM pg_constraint
        WHERE conrelid = 'payment_events'::regclass
          AND contype = 'c'
          AND pg_get_constraintdef(oid) ILIKE '%DUPLICATE_FLAGGED%'
          AND conname NOT LIKE 'c06_%'
    LOOP
        EXECUTE format('ALTER TABLE payment_events DROP CONSTRAINT %I', con.conname);
    END LOOP;
END $$;

ALTER TABLE payment_events
    DROP CONSTRAINT IF EXISTS c06_payment_event_kind;

ALTER TABLE payment_events
    ADD CONSTRAINT c06_payment_event_kind CHECK (kind IN (
        'RECORDED',
        'UNAPPLIED_APPLY',
        'ALLOCATION_REVERSED',
        'REFUNDED',
        'CHARGEBACKED',
        'DUPLICATE_FLAGGED',
        'REVERSED',
        'CORRECTED'
    ));
