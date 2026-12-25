-- Opening balances (spec suite-payments-onboarding-workbench, requirement 5).
--
-- One batch is everything a workspace starts its books with: a trial balance
-- as of a date and the open customer invoices and supplier bills behind its
-- receivable and payable balances. The batch records what was entered and what
-- it posted (one journal and one document per open item), so reversing it can
-- undo exactly that and nothing else.
--
-- History is never rewritten. A batch is POSTED, and may move once to
-- REVERSED; its lines and items never change. A book has at most one POSTED
-- batch at a time.
CREATE TABLE IF NOT EXISTS opening_batches (
    batch_id             UUID PRIMARY KEY,
    entity_id            UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    book_id              UUID NOT NULL REFERENCES books (id),
    as_of_date           DATE NOT NULL,
    currency             CHAR(3) NOT NULL,
    status               VARCHAR(8) NOT NULL DEFAULT 'POSTED'
                         CHECK (status IN ('POSTED', 'REVERSED')),
    -- The account the open items are booked against, so the trial balance's
    -- control balances and the documents meet at zero.
    clearing_account_id  UUID NOT NULL REFERENCES chart_of_accounts (id),
    -- NULL when the trial balance held only control accounts.
    journal_id           UUID,
    total_debit          NUMERIC(28,4) NOT NULL CHECK (total_debit >= 0),
    total_credit         NUMERIC(28,4) NOT NULL CHECK (total_credit >= 0),
    receivables_total    NUMERIC(28,4) NOT NULL CHECK (receivables_total >= 0),
    payables_total       NUMERIC(28,4) NOT NULL CHECK (payables_total >= 0),
    posted_command_id    UUID NOT NULL,
    posted_by_kind       VARCHAR(24) NOT NULL,
    posted_by_id         UUID NOT NULL,
    posted_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    reversal_date        DATE,
    reversal_journal_id  UUID,
    reversal_reason      TEXT,
    reversed_command_id  UUID,
    reversed_by_kind     VARCHAR(24),
    reversed_by_id       UUID,
    reversed_at          TIMESTAMPTZ,
    CHECK (total_debit = total_credit),
    CHECK ((status = 'REVERSED') = (reversed_command_id IS NOT NULL)),
    CHECK ((status = 'REVERSED') = (reversed_at IS NOT NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS opening_batches_one_posted
    ON opening_batches (book_id) WHERE status = 'POSTED';
CREATE INDEX IF NOT EXISTS opening_batches_book_idx
    ON opening_batches (book_id, posted_at DESC);

CREATE TABLE IF NOT EXISTS opening_batch_lines (
    batch_id        UUID NOT NULL REFERENCES opening_batches (batch_id),
    ordinal         INTEGER NOT NULL CHECK (ordinal > 0),
    account_id      UUID NOT NULL REFERENCES chart_of_accounts (id),
    account_number  VARCHAR(31) NOT NULL,
    debit           NUMERIC(28,4) NOT NULL DEFAULT 0 CHECK (debit >= 0),
    credit          NUMERIC(28,4) NOT NULL DEFAULT 0 CHECK (credit >= 0),
    PRIMARY KEY (batch_id, ordinal),
    UNIQUE (batch_id, account_id),
    CHECK ((debit > 0) <> (credit > 0))
);

CREATE TABLE IF NOT EXISTS opening_batch_items (
    item_id        UUID PRIMARY KEY,
    batch_id       UUID NOT NULL REFERENCES opening_batches (batch_id),
    side           VARCHAR(10) NOT NULL CHECK (side IN ('RECEIVABLE', 'PAYABLE')),
    ordinal        INTEGER NOT NULL CHECK (ordinal > 0),
    party_id       UUID NOT NULL REFERENCES parties (party_id),
    -- The number the invoice or bill had where it came from.
    reference      VARCHAR(80) NOT NULL CHECK (btrim(reference) <> ''),
    document_date  DATE NOT NULL,
    due_date       DATE NOT NULL,
    amount         NUMERIC(28,4) NOT NULL CHECK (amount > 0),
    currency       CHAR(3) NOT NULL,
    -- The document this item was issued as, and the open item it made.
    header_id      UUID NOT NULL UNIQUE,
    open_item_id   UUID NOT NULL,
    journal_id     UUID,
    UNIQUE (batch_id, side, ordinal)
);
CREATE INDEX IF NOT EXISTS opening_batch_items_batch_idx
    ON opening_batch_items (batch_id);

CREATE OR REPLACE FUNCTION opening_batches_guard() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'opening_batches rows are never deleted';
    END IF;
    IF OLD.status <> 'POSTED' OR NEW.status <> 'REVERSED' THEN
        RAISE EXCEPTION 'an opening batch only moves from POSTED to REVERSED';
    END IF;
    IF NEW.batch_id <> OLD.batch_id OR NEW.entity_id <> OLD.entity_id
       OR NEW.book_id <> OLD.book_id OR NEW.as_of_date <> OLD.as_of_date
       OR NEW.currency <> OLD.currency
       OR NEW.clearing_account_id <> OLD.clearing_account_id
       OR NEW.journal_id IS DISTINCT FROM OLD.journal_id
       OR NEW.total_debit <> OLD.total_debit OR NEW.total_credit <> OLD.total_credit
       OR NEW.receivables_total <> OLD.receivables_total
       OR NEW.payables_total <> OLD.payables_total
       OR NEW.posted_command_id <> OLD.posted_command_id
       OR NEW.posted_by_kind <> OLD.posted_by_kind OR NEW.posted_by_id <> OLD.posted_by_id
       OR NEW.posted_at <> OLD.posted_at THEN
        RAISE EXCEPTION 'what an opening batch posted cannot be changed';
    END IF;
    RETURN NEW;
END;
$$;
DROP TRIGGER IF EXISTS trg_opening_batches_guard ON opening_batches;
CREATE TRIGGER trg_opening_batches_guard BEFORE UPDATE OR DELETE ON opening_batches
    FOR EACH ROW EXECUTE FUNCTION opening_batches_guard();

CREATE OR REPLACE FUNCTION opening_batch_rows_frozen() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION '% rows are never changed or deleted', TG_TABLE_NAME;
END;
$$;
DROP TRIGGER IF EXISTS trg_opening_batch_lines_frozen ON opening_batch_lines;
CREATE TRIGGER trg_opening_batch_lines_frozen BEFORE UPDATE OR DELETE ON opening_batch_lines
    FOR EACH ROW EXECUTE FUNCTION opening_batch_rows_frozen();
DROP TRIGGER IF EXISTS trg_opening_batch_items_frozen ON opening_batch_items;
CREATE TRIGGER trg_opening_batch_items_frozen BEFORE UPDATE OR DELETE ON opening_batch_items
    FOR EACH ROW EXECUTE FUNCTION opening_batch_rows_frozen();
