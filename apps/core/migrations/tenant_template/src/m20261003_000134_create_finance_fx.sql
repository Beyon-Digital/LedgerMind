-- E01 — FX settlement, stored rates and revaluation (tenant schema).
--
--   * `fx_rate_versions` + `fx_rates` — the stored rate book. A version is
--     one provenance-bound publication (a feed drop or an approved manual
--     entry); its rate rows are append-only facts. Nothing ever rewrites a
--     published version — a feed update creates a NEW version, so a posting
--     that bound version V keeps V forever (handoff §14.1: replays never
--     refetch, feed updates never rewrite posted amounts).
--   * `fx_conversions` — the bound conversion spine. Every functional amount
--     that lands on a journal from a non-functional source records: the
--     source amount/currency, the functional amount/currency, the direction,
--     the exact rate + version bound, the rounding mode, and the rounding
--     residual (precision-and-rounding.md's conversion-record contract).
--     `item_carry_delta` is the signed functional-carrying movement the leg
--     caused on its open item; `advance_delta` is the signed functional
--     movement on the settlement residual; `recognized` is the signed
--     realized FX result recognized on this leg (+ = gain).
--   * `fx_revaluation_runs` + `fx_revaluation_lines` — versioned period-end
--     revaluation schedules with full per-item lineage. A run binds one rate
--     version and one policy label; reversing a run posts a mirrored journal
--     and flips its status — historical postings are never mutated.
--
-- Idempotent: CREATE TABLE IF NOT EXISTS / CREATE INDEX IF NOT EXISTS /
-- DROP TRIGGER IF EXISTS + CREATE TRIGGER / CREATE OR REPLACE FUNCTION.
-- VARCHAR + CHECK vocabularies (no enum types). No CREATE INDEX
-- CONCURRENTLY (template application wraps in an outer transaction).

-- ---------------------------------------------------------------------------
-- Widen `account_role_mappings` (C01) — add the four FX roles so realized /
-- unrealized gain & loss accounts bind through the same (book, role,
-- currency) resolution table. The column is VARCHAR(31) behind an inline
-- CHECK; discover the unnamed check by its definition text, drop it, and
-- re-add the widened vocabulary as a named constraint (C06 precedent:
-- lanes may widen sibling CHECKs via migration, never by editing files).
-- ---------------------------------------------------------------------------

DO $$
DECLARE
    c record;
BEGIN
    IF EXISTS (SELECT 1 FROM pg_class WHERE relname = 'account_role_mappings'
               AND relnamespace = current_schema()::regnamespace) THEN
        FOR c IN
            SELECT con.conname AS name
            FROM pg_constraint con
            JOIN pg_class rel ON rel.oid = con.conrelid
            JOIN pg_namespace nsp ON nsp.oid = rel.relnamespace
            WHERE rel.relname = 'account_role_mappings'
              AND nsp.nspname = current_schema()
              AND con.contype = 'c'
              AND pg_get_constraintdef(con.oid) ILIKE '%AR_CONTROL%'
        LOOP
            EXECUTE format('ALTER TABLE account_role_mappings DROP CONSTRAINT %I', c.name);
        END LOOP;
        IF NOT EXISTS (
            SELECT 1 FROM pg_constraint con
            JOIN pg_class rel ON rel.oid = con.conrelid
            JOIN pg_namespace nsp ON nsp.oid = rel.relnamespace
            WHERE rel.relname = 'account_role_mappings'
              AND nsp.nspname = current_schema()
              AND con.conname = 'account_role_mappings_role_check'
        ) THEN
            ALTER TABLE account_role_mappings
                ADD CONSTRAINT account_role_mappings_role_check
                CHECK (account_role IN (
                    'AR_CONTROL', 'AP_CONTROL', 'CUSTOMER_ADVANCE',
                    'VENDOR_ADVANCE', 'REVENUE_DEFAULT', 'EXPENSE_DEFAULT',
                    'TAX_PAYABLE', 'TAX_RECEIVABLE', 'BANK_FEES', 'SUSPENSE',
                    'FX_GAIN_REALIZED', 'FX_LOSS_REALIZED',
                    'FX_UNREALIZED_GAIN', 'FX_UNREALIZED_LOSS'));
        END IF;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- Stored rate provenance — one version row per publication, append-only
-- rate rows under it. Resolution binds the newest version effective on or
-- before the value date (or an explicitly named version); the bound version
-- id lands on every conversion/posting that used it.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS fx_rate_versions (
    rate_version_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    source VARCHAR(7) NOT NULL,
    source_name VARCHAR(63) NOT NULL,
    version_label VARCHAR(63) NOT NULL,
    effective_date DATE NOT NULL,
    approved_by_kind VARCHAR(15),
    approved_by_id UUID,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    seq BIGSERIAL,
    UNIQUE (entity_id, source, source_name, version_label),
    CHECK (source IN ('FEED', 'MANUAL')),
    CHECK ((source = 'MANUAL') = (approved_by_kind IS NOT NULL
           AND approved_by_id IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_fx_rate_versions_entity
    ON fx_rate_versions (entity_id, effective_date, seq);

CREATE TABLE IF NOT EXISTS fx_rates (
    rate_id UUID PRIMARY KEY,
    rate_version_id UUID NOT NULL
        REFERENCES fx_rate_versions (rate_version_id),
    entity_id UUID NOT NULL,
    base_currency VARCHAR(3) NOT NULL,
    quote_currency VARCHAR(3) NOT NULL,
    rate NUMERIC(38,12) NOT NULL,
    value_date DATE NOT NULL,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (rate_version_id, base_currency, quote_currency),
    CHECK (rate > 0),
    CHECK (base_currency <> quote_currency)
);
CREATE INDEX IF NOT EXISTS idx_fx_rates_pair
    ON fx_rates (entity_id, base_currency, quote_currency);

-- ---------------------------------------------------------------------------
-- The conversion spine — one append-only row per bound conversion leg.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS fx_conversions (
    conversion_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID NOT NULL,
    purpose VARCHAR(7) NOT NULL,
    rate_version_id UUID NOT NULL
        REFERENCES fx_rate_versions (rate_version_id),
    rate_id UUID NOT NULL REFERENCES fx_rates (rate_id),
    direction VARCHAR(13) NOT NULL,
    source_currency VARCHAR(3) NOT NULL,
    source_amount NUMERIC(28,4) NOT NULL,
    functional_currency VARCHAR(3) NOT NULL,
    functional_amount NUMERIC(28,4) NOT NULL,
    item_carry_delta NUMERIC(28,4) NOT NULL DEFAULT 0,
    advance_delta NUMERIC(28,4) NOT NULL DEFAULT 0,
    recognized NUMERIC(28,4) NOT NULL DEFAULT 0,
    rounding_mode VARCHAR(15) NOT NULL DEFAULT 'HALF_EVEN',
    rounding_residual NUMERIC(38,12) NOT NULL DEFAULT 0,
    value_date DATE NOT NULL,
    subject_kind VARCHAR(12) NOT NULL,
    subject_id UUID NOT NULL,
    journal_id UUID,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    CHECK (purpose IN ('ISSUE', 'SETTLE', 'PARK', 'REVERT')),
    CHECK (direction IN ('BASE_TO_QUOTE', 'QUOTE_TO_BASE')),
    CHECK (subject_kind IN
           ('OPEN_ITEM', 'ALLOCATION', 'SETTLEMENT', 'DOCUMENT')),
    CHECK (source_amount > 0),
    CHECK (functional_amount >= 0)
);
CREATE INDEX IF NOT EXISTS idx_fx_conversions_subject
    ON fx_conversions (subject_kind, subject_id);
CREATE INDEX IF NOT EXISTS idx_fx_conversions_entity
    ON fx_conversions (entity_id, purpose);

-- ---------------------------------------------------------------------------
-- Versioned revaluation schedules.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS fx_revaluation_runs (
    revaluation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID NOT NULL,
    policy_version VARCHAR(63) NOT NULL,
    as_of_date DATE NOT NULL,
    rate_version_id UUID NOT NULL
        REFERENCES fx_rate_versions (rate_version_id),
    status VARCHAR(10) NOT NULL,
    journal_id UUID,
    reversal_journal_id UUID,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    reversed_at TIMESTAMPTZ,
    reversed_command_id UUID,
    row_version BIGINT NOT NULL DEFAULT 1,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    UNIQUE (entity_id, book_id, policy_version, as_of_date),
    CHECK (status IN ('POSTED', 'REVERSED')),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_fx_revaluation_runs_book
    ON fx_revaluation_runs (entity_id, book_id, as_of_date);

CREATE TABLE IF NOT EXISTS fx_revaluation_lines (
    line_id UUID PRIMARY KEY,
    revaluation_id UUID NOT NULL
        REFERENCES fx_revaluation_runs (revaluation_id),
    entity_id UUID NOT NULL,
    side VARCHAR(2) NOT NULL,
    open_item_id UUID NOT NULL,
    currency VARCHAR(3) NOT NULL,
    transaction_open NUMERIC(28,4) NOT NULL,
    prior_carry NUMERIC(28,4) NOT NULL,
    revalued_carry NUMERIC(28,4) NOT NULL,
    adjustment NUMERIC(28,4) NOT NULL,
    rate_version_id UUID NOT NULL
        REFERENCES fx_rate_versions (rate_version_id),
    rate_id UUID NOT NULL REFERENCES fx_rates (rate_id),
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (revaluation_id, open_item_id),
    CHECK (side IN ('AR', 'AP')),
    CHECK (transaction_open >= 0)
);
CREATE INDEX IF NOT EXISTS idx_fx_revaluation_lines_item
    ON fx_revaluation_lines (open_item_id);

-- ---------------------------------------------------------------------------
-- Guards — append-only fact tables deny mutation; the run row carries a
-- row_version CAS, frozen identity fields, write-once reversal stamps, and
-- the single lifecycle edge POSTED -> REVERSED.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION fx_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION fx_run_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_cas:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.revaluation_id IS DISTINCT FROM OLD.revaluation_id
        OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
        OR NEW.book_id IS DISTINCT FROM OLD.book_id
        OR NEW.policy_version IS DISTINCT FROM OLD.policy_version
        OR NEW.as_of_date IS DISTINCT FROM OLD.as_of_date
        OR NEW.rate_version_id IS DISTINCT FROM OLD.rate_version_id
        OR NEW.journal_id IS DISTINCT FROM OLD.journal_id
        OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
        OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF OLD.status = 'REVERSED' THEN
        RAISE EXCEPTION 'lifecycle_terminal:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.status IS DISTINCT FROM 'REVERSED' THEN
        RAISE EXCEPTION 'lifecycle_edge:% -> %', OLD.status, NEW.status
            USING ERRCODE = 'P0001';
    END IF;
    IF NEW.reversed_at IS NULL OR NEW.reversed_command_id IS NULL THEN
        RAISE EXCEPTION 'reversal_stamps_required:%', TG_TABLE_NAME
            USING ERRCODE = 'P0001';
    END IF;
    -- The mirror journal is mandatory exactly when the run posted one
    -- (an all-zero schedule has no journal to mirror).
    IF (NEW.journal_id IS NOT NULL) <> (NEW.reversal_journal_id IS NOT NULL) THEN
        RAISE EXCEPTION 'reversal_journal_mirror_required:%', TG_TABLE_NAME
            USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS fx_rate_versions_append_only ON fx_rate_versions;
CREATE TRIGGER fx_rate_versions_append_only BEFORE UPDATE OR DELETE
    ON fx_rate_versions FOR EACH ROW EXECUTE FUNCTION fx_append_only();
DROP TRIGGER IF EXISTS fx_rates_append_only ON fx_rates;
CREATE TRIGGER fx_rates_append_only BEFORE UPDATE OR DELETE
    ON fx_rates FOR EACH ROW EXECUTE FUNCTION fx_append_only();
DROP TRIGGER IF EXISTS fx_conversions_append_only ON fx_conversions;
CREATE TRIGGER fx_conversions_append_only BEFORE UPDATE OR DELETE
    ON fx_conversions FOR EACH ROW EXECUTE FUNCTION fx_append_only();
DROP TRIGGER IF EXISTS fx_revaluation_lines_append_only ON fx_revaluation_lines;
CREATE TRIGGER fx_revaluation_lines_append_only BEFORE UPDATE OR DELETE
    ON fx_revaluation_lines FOR EACH ROW EXECUTE FUNCTION fx_append_only();
DROP TRIGGER IF EXISTS fx_revaluation_runs_guard ON fx_revaluation_runs;
CREATE TRIGGER fx_revaluation_runs_guard BEFORE UPDATE OR DELETE
    ON fx_revaluation_runs FOR EACH ROW EXECUTE FUNCTION fx_run_guard();
