-- Payment runs (spec payment-runs): approved payment intents grouped into one
-- bank file. A run stores what the file was built from, never the file and
-- never an account number.

ALTER TABLE payment_intents DROP CONSTRAINT IF EXISTS payment_intents_lifecycle_check;
ALTER TABLE payment_intents ADD CONSTRAINT payment_intents_lifecycle_check
    CHECK (lifecycle IN ('PREPARED','APPROVED','REJECTED','RELEASED_SANDBOX',
                         'RELEASE_DISABLED','CANCELLED',
                         'RELEASED_TO_FILE','PAID','FILE_RETURNED'));
ALTER TABLE payment_intent_events DROP CONSTRAINT IF EXISTS payment_intent_events_kind_check;
ALTER TABLE payment_intent_events ADD CONSTRAINT payment_intent_events_kind_check
    CHECK (kind IN ('PREPARED','APPROVED','REJECTED','RELEASED_SANDBOX',
                    'RELEASE_DISABLED','CANCELLED',
                    'RELEASED_TO_FILE','PAID','FILE_RETURNED'));
-- What blocks a bill: the intents that are in an exported file.
CREATE INDEX IF NOT EXISTS idx_payment_intents_in_file
    ON payment_intents USING gin (targets jsonb_path_ops) WHERE lifecycle = 'RELEASED_TO_FILE';

-- The guard as before, with the three new edges.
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
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'payment_intents event_seq is monotonic';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

-- Our own account number, sealed like a payee's (`bank_detail_secrets`).
ALTER TABLE bank_accounts ADD COLUMN IF NOT EXISTS secret_ref VARCHAR(36)
    CHECK (secret_ref ~ '^bds_[0-9a-f]{32}$');

CREATE TABLE IF NOT EXISTS payment_runs (
    run_id             UUID PRIMARY KEY,
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    book_id            UUID NOT NULL REFERENCES books (id),
    bank_account_id    UUID NOT NULL REFERENCES bank_accounts (bank_account_id),
    funding_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    currency           VARCHAR(3) NOT NULL,
    pay_date           DATE NOT NULL,
    format             VARCHAR(24) NOT NULL,
    status             VARCHAR(16) NOT NULL DEFAULT 'DRAFT',
    line_count         INTEGER NOT NULL,
    control_total      NUMERIC(28,4) NOT NULL,
    -- Pinned at export: all a download needs to build the same bytes.
    payer_name         VARCHAR(255),
    payer_secret_ref   VARCHAR(36),
    writer_version     INTEGER,
    message_id         VARCHAR(35),
    file_created_at    TIMESTAMPTZ,
    file_name          VARCHAR(120),
    file_sha256        CHAR(64),
    created_command_id UUID NOT NULL,
    created_by_kind    VARCHAR(24) NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    exported_command_id UUID,
    exported_by_id     UUID,
    exported_at        TIMESTAMPTZ,
    ended_at           TIMESTAMPTZ,
    row_version        BIGINT NOT NULL DEFAULT 1,
    CHECK (format IN ('PAIN_001_001_03','IN_NEFT_RTGS_CSV')),
    CHECK (status IN ('DRAFT','EXPORTED','CLOSED','CANCELLED')),
    CHECK (line_count >= 0 AND control_total >= 0),
    CHECK ((status IN ('EXPORTED','CLOSED')) = (file_sha256 IS NOT NULL)),
    CHECK (file_sha256 IS NULL OR num_nulls(payer_name, payer_secret_ref, writer_version,
        message_id, file_created_at, file_name, exported_command_id, exported_by_id,
        exported_at) = 0),
    CHECK ((status IN ('CLOSED','CANCELLED')) = (ended_at IS NOT NULL)),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_payment_runs_list
    ON payment_runs (entity_id, status, pay_date, run_id);

CREATE TABLE IF NOT EXISTS payment_run_lines (
    line_id            UUID PRIMARY KEY,
    run_id             UUID NOT NULL REFERENCES payment_runs (run_id),
    entity_id          UUID NOT NULL,
    intent_id          UUID NOT NULL REFERENCES payment_intents (intent_id),
    party_id           UUID NOT NULL REFERENCES parties (party_id),
    amount             NUMERIC(28,4) NOT NULL,
    method             VARCHAR(12) NOT NULL,
    -- Sent to the bank, and looked for in its statement.
    payment_reference  VARCHAR(35) NOT NULL,
    state              VARCHAR(12) NOT NULL DEFAULT 'INCLUDED',
    -- Pinned at export.
    payee_name         VARCHAR(255),
    payee_secret_ref   VARCHAR(36),
    remittance         VARCHAR(500),
    -- How it ended.
    payment_id         UUID REFERENCES payment_records (payment_id),
    bank_line_id       UUID REFERENCES bank_statement_lines (bank_line_id),
    return_reason      VARCHAR(255),
    updated_command_id UUID NOT NULL,
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version        BIGINT NOT NULL DEFAULT 1,
    UNIQUE (run_id, intent_id),
    CHECK (amount > 0),
    CHECK (method IN ('NEFT','RTGS','TRANSFER')),
    CHECK (state IN ('INCLUDED','REMOVED','CANCELLED','IN_FILE','PAID','RETURNED')),
    CHECK ((state IN ('IN_FILE','PAID','RETURNED')) = (payee_secret_ref IS NOT NULL)),
    CHECK (payee_secret_ref IS NULL OR (payee_name IS NOT NULL AND remittance IS NOT NULL)),
    CHECK ((state = 'PAID') = (payment_id IS NOT NULL)),
    CHECK ((state = 'PAID') = (bank_line_id IS NOT NULL)),
    CHECK ((state = 'RETURNED') = (return_reason IS NOT NULL)),
    CHECK (row_version > 0)
);
-- An intent is in at most one open run, and is never paid twice.
CREATE UNIQUE INDEX IF NOT EXISTS uq_payment_run_lines_open_intent
    ON payment_run_lines (intent_id) WHERE state IN ('INCLUDED','IN_FILE','PAID');
CREATE UNIQUE INDEX IF NOT EXISTS uq_payment_run_lines_bank_line
    ON payment_run_lines (bank_line_id) WHERE bank_line_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_payment_run_lines_in_file
    ON payment_run_lines (entity_id, amount) WHERE state = 'IN_FILE';

CREATE OR REPLACE FUNCTION payment_runs_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:payment_runs';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:payment_runs';
    END IF;
    IF (NEW.run_id, NEW.entity_id, NEW.book_id, NEW.bank_account_id, NEW.funding_account_id,
        NEW.currency, NEW.pay_date, NEW.format, NEW.created_command_id, NEW.created_by_kind,
        NEW.created_by_id, NEW.created_at)
       IS DISTINCT FROM
       (OLD.run_id, OLD.entity_id, OLD.book_id, OLD.bank_account_id, OLD.funding_account_id,
        OLD.currency, OLD.pay_date, OLD.format, OLD.created_command_id, OLD.created_by_kind,
        OLD.created_by_id, OLD.created_at) THEN
        RAISE EXCEPTION 'frozen_column_violation:payment_runs';
    END IF;
    -- What was exported never changes.
    IF OLD.status <> 'DRAFT' AND
       (NEW.line_count, NEW.control_total, NEW.payer_name, NEW.payer_secret_ref,
        NEW.writer_version, NEW.message_id, NEW.file_created_at, NEW.file_name,
        NEW.file_sha256, NEW.exported_command_id, NEW.exported_by_id, NEW.exported_at)
       IS DISTINCT FROM
       (OLD.line_count, OLD.control_total, OLD.payer_name, OLD.payer_secret_ref,
        OLD.writer_version, OLD.message_id, OLD.file_created_at, OLD.file_name,
        OLD.file_sha256, OLD.exported_command_id, OLD.exported_by_id, OLD.exported_at) THEN
        RAISE EXCEPTION 'exported_run_violation:payment_runs';
    END IF;
    IF NEW.status <> OLD.status AND NOT (
           (OLD.status = 'DRAFT' AND NEW.status IN ('EXPORTED','CANCELLED'))
        OR (OLD.status = 'EXPORTED' AND NEW.status = 'CLOSED')) THEN
        RAISE EXCEPTION 'payment_runs status % -> % is not permitted', OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS payment_runs_guard ON payment_runs;
CREATE TRIGGER payment_runs_guard BEFORE UPDATE OR DELETE ON payment_runs
    FOR EACH ROW EXECUTE FUNCTION payment_runs_guard();

CREATE OR REPLACE FUNCTION payment_run_lines_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:payment_run_lines';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:payment_run_lines';
    END IF;
    IF (NEW.line_id, NEW.run_id, NEW.entity_id, NEW.intent_id, NEW.party_id, NEW.amount,
        NEW.method, NEW.payment_reference)
       IS DISTINCT FROM
       (OLD.line_id, OLD.run_id, OLD.entity_id, OLD.intent_id, OLD.party_id, OLD.amount,
        OLD.method, OLD.payment_reference) THEN
        RAISE EXCEPTION 'frozen_column_violation:payment_run_lines';
    END IF;
    IF OLD.state <> 'INCLUDED' AND
       (NEW.payee_name, NEW.payee_secret_ref, NEW.remittance)
       IS DISTINCT FROM (OLD.payee_name, OLD.payee_secret_ref, OLD.remittance) THEN
        RAISE EXCEPTION 'exported_line_violation:payment_run_lines';
    END IF;
    IF NOT ((OLD.state = 'INCLUDED' AND NEW.state IN ('REMOVED','CANCELLED','IN_FILE'))
         OR (OLD.state = 'IN_FILE' AND NEW.state IN ('PAID','RETURNED'))) THEN
        RAISE EXCEPTION 'payment_run_lines state % -> % is not permitted', OLD.state, NEW.state;
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS payment_run_lines_guard ON payment_run_lines;
CREATE TRIGGER payment_run_lines_guard BEFORE UPDATE OR DELETE ON payment_run_lines
    FOR EACH ROW EXECUTE FUNCTION payment_run_lines_guard();
