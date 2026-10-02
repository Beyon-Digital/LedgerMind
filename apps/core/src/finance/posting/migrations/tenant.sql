-- P07 — posting projection tables (tenant side).
--
-- `book_journals`: posted journal headers — deterministic identity (the
-- `journal:0` effect derivation of the command identity), the covering
-- fiscal period they were gated through, the commit-ordered per-book
-- number, and lineage back to the ledger event + command receipt.
-- `book_journal_lines`: the exact posted lines (§6.6) — source event,
-- journal, stable ordinal, account, book, accounting date, transaction and
-- functional amounts/currencies, dimension set, tax snapshot.
-- `book_heads`: the transactional per-book head — a commit-ordered
-- watermark advanced under its row lock; never derived from a sequence's
-- maximum (§6.6 — a rolled-back post consumes no number).
--
-- All statements are idempotent so `ddl.rs`, bootstrap, and the registered
-- migration can all apply this file safely. Names are intentionally
-- unqualified: the applier scopes the tenant schema through
-- `SET LOCAL search_path`.

-- book_heads — one row per book; the head row's own lock serializes the
-- watermark advance (the documented tail of the posting lock order).
CREATE TABLE IF NOT EXISTS book_heads (
    book_id          UUID PRIMARY KEY REFERENCES books(id),
    head             BIGINT       NOT NULL DEFAULT 0,
    last_journal_id  UUID         NULL,
    updated_at       TIMESTAMPTZ  NOT NULL DEFAULT NOW()
);

-- book_journals — posted journal headers; `id` is the deterministic
-- journal identity (stable across replay, independent of display numbers).
CREATE TABLE IF NOT EXISTS book_journals (
    id               UUID PRIMARY KEY,
    book_id          UUID        NOT NULL REFERENCES books(id),
    entity_id        UUID        NOT NULL REFERENCES legal_entity_profile(entity_id),
    fiscal_period_id UUID        NOT NULL REFERENCES fiscal_periods(id),
    head_seq         BIGINT      NOT NULL,
    accounting_date  DATE        NOT NULL,
    description      TEXT        NOT NULL DEFAULT '',
    source_event_id  UUID        NOT NULL,
    -- command_receipts lineage — a bare UUID (receipts are terminal facts;
    -- no FK so a receipt can never masquerade as produced-by this table).
    command_id       UUID        NOT NULL,
    reversal_of      UUID        NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (book_id, head_seq)
);
CREATE INDEX IF NOT EXISTS idx_book_journals_book_date
    ON book_journals (book_id, accounting_date);
CREATE INDEX IF NOT EXISTS idx_book_journals_event
    ON book_journals (source_event_id);
CREATE INDEX IF NOT EXISTS idx_book_journals_command
    ON book_journals (command_id);

-- book_journal_lines — the book-aware projection rows (§6.6). `ordinal` is
-- the stable line order inside the journal; both transaction and
-- functional amounts ride every row (equal until E01 FX). The CHECK pins
-- the validated shape: non-negative, never both-sides-positive.
CREATE TABLE IF NOT EXISTS book_journal_lines (
    -- ids are deterministic derivations of the command identity — the
    -- writer always supplies them; no generated default.
    id                 UUID PRIMARY KEY,
    journal_id         UUID NOT NULL REFERENCES book_journals(id),
    book_id            UUID NOT NULL REFERENCES books(id),
    ordinal            INTEGER NOT NULL,
    account_id         UUID NOT NULL REFERENCES chart_of_accounts(id),
    account_number     VARCHAR(31) NOT NULL,
    accounting_date    DATE NOT NULL,
    debit_amount       NUMERIC(28,4) NOT NULL DEFAULT 0.0000,
    credit_amount      NUMERIC(28,4) NOT NULL DEFAULT 0.0000,
    currency           CHAR(3) NOT NULL,
    functional_debit   NUMERIC(28,4) NOT NULL DEFAULT 0.0000,
    functional_credit  NUMERIC(28,4) NOT NULL DEFAULT 0.0000,
    functional_currency CHAR(3) NOT NULL,
    dimension_set_id   UUID NULL REFERENCES dimension_sets(id),
    tax_snapshot       JSONB NULL,
    source_event_id    UUID NOT NULL,
    posted_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (debit_amount >= 0 AND credit_amount >= 0
           AND NOT (debit_amount > 0 AND credit_amount > 0))
);
CREATE UNIQUE INDEX IF NOT EXISTS book_journal_lines_ordinal
    ON book_journal_lines (journal_id, ordinal);
CREATE INDEX IF NOT EXISTS idx_book_journal_lines_account
    ON book_journal_lines (account_id, accounting_date);
CREATE INDEX IF NOT EXISTS idx_book_journal_lines_book
    ON book_journal_lines (book_id, accounting_date);
CREATE INDEX IF NOT EXISTS idx_book_journal_lines_event
    ON book_journal_lines (source_event_id);
