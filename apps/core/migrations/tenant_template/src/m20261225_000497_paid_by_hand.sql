-- A payment made by hand (`SANDBOX`) states how it was paid, with the person's
-- own reference (a cheque's number, a UPI or bank reference), and may name no
-- payee. A payment that goes in a bank file always names one. Every statement
-- can run again.
ALTER TABLE payment_intents
    ALTER COLUMN beneficiary_id DROP NOT NULL,
    ALTER COLUMN beneficiary_revision DROP NOT NULL,
    ADD COLUMN IF NOT EXISTS paid_by VARCHAR(16),
    ADD COLUMN IF NOT EXISTS paid_reference VARCHAR(64);

ALTER TABLE payment_intents DROP CONSTRAINT IF EXISTS payment_intents_payee_check;
ALTER TABLE payment_intents ADD CONSTRAINT payment_intents_payee_check CHECK (
    (beneficiary_id IS NULL) = (beneficiary_revision IS NULL)
    AND (beneficiary_id IS NOT NULL OR (connector = 'SANDBOX' AND paid_by IS NOT NULL)));

ALTER TABLE payment_intents DROP CONSTRAINT IF EXISTS payment_intents_paid_by_check;
ALTER TABLE payment_intents ADD CONSTRAINT payment_intents_paid_by_check CHECK (
    (paid_by IS NULL OR paid_by IN ('CASH','CHEQUE','BANK_TRANSFER','UPI','OTHER'))
    AND (connector = 'SANDBOX' OR (paid_by IS NULL AND paid_reference IS NULL))
    AND (paid_by IS DISTINCT FROM 'CHEQUE' OR paid_reference IS NOT NULL)
    AND (paid_reference IS NULL OR length(paid_reference) > 0));

-- The guard as before, with a payee that may be missing. How it was paid is part
-- of what was approved; a reference left out then may be added once.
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
        OR NEW.beneficiary_id IS DISTINCT FROM OLD.beneficiary_id
        OR NEW.beneficiary_revision IS DISTINCT FROM OLD.beneficiary_revision
        OR NEW.funding_account_id <> OLD.funding_account_id
        OR NEW.value_date <> OLD.value_date
        OR NEW.connector <> OLD.connector
        OR NEW.paid_by IS DISTINCT FROM OLD.paid_by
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
                ('RELEASED_SANDBOX','RELEASE_DISABLED','RELEASED_TO_FILE','CANCELLED'))
         OR (OLD.lifecycle = 'RELEASED_TO_FILE' AND NEW.lifecycle IN
                ('PAID','FILE_RETURNED'))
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
    IF OLD.paid_reference IS NOT NULL
        AND NEW.paid_reference IS DISTINCT FROM OLD.paid_reference THEN
        RAISE EXCEPTION 'payment_intents paid_reference is write-once';
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'payment_intents event_seq is monotonic';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;
