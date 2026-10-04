-- X04 — isolated experimental scenario engine (§15.4) — per-tenant
-- simulation namespace. Applied with SET LOCAL search_path to the tenant
-- schema; all names intentionally unqualified and idempotent.
--
-- Design contract:
--  * Everything scenario state lands ONLY in `simulation_*` tables —
--    never in `events`, `projected_ledger_entries`, or the `book_*`
--    projections (§15.4 "writes land ONLY in scenario state").
--  * `simulation_authoritative_write_guard` + its triggers are the
--    STORAGE-level isolation leg: while `SET LOCAL app.simulation_run
--    = 'on'` is in force, ANY write to the authoritative financial
--    tables (event store, legacy projection, book projections, books,
--    calendar, chart) raises `simulation_no_authoritative_write` —
--    hostile code inside a scenario transaction cannot reach the real
--    ledger even if it bypasses the typed surface. The GUC is
--    transaction-local and dies with it; normal posting paths never
--    set it and are unaffected.
--  * `simulation_scenarios` + `simulation_journal_batches` are mutable
--    headers: status transitions go through row_version CAS updates.
--    Every other table is strictly append-only — guard triggers reject
--    UPDATE and DELETE (a run, report, proposal, baseline or
--    hypothetical line is recorded history of what was tried).
--  * `disclosure` is CHECK-enforced to the fixed hypothetical string on
--    every artifact row; assumptions + source_cutoff ride on the
--    scenario, run, report and proposal rows.
--  * `manifest_id` REFERENCES the X03 snapshot manifest — the pinned
--    input is a stored fact, not a request hint.

-- ---------------------------------------------------------------------------
-- simulation_scenarios — the mutable scenario header. `source_cutoff`
-- denormalizes the manifest's pin ({recorded_heads, accounting_cutoff,
-- window_from, recorded_at, manifest_id}) so every later artifact can
-- disclose its basis without re-reading the manifest store.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS simulation_scenarios (
    scenario_id      UUID        PRIMARY KEY,
    entity_id        UUID        NOT NULL
                     REFERENCES legal_entity_profile(entity_id),
    book_id          UUID        NOT NULL
                     REFERENCES books(id),
    manifest_id      UUID        NOT NULL
                     REFERENCES temporal_snapshot_manifests(manifest_id),
    label            VARCHAR(200) NOT NULL,
    status           VARCHAR(16) NOT NULL DEFAULT 'OPEN'
                     CHECK (status IN ('OPEN','PROMOTED','ABANDONED')),
    assumptions      JSONB       NOT NULL DEFAULT '{}',
    limits           JSONB       NOT NULL,
    -- {"manifest_id","recorded_heads","accounting_cutoff","window_from",
    --  "recorded_at","pg_snapshot","content_digest"} — the disclosed basis.
    source_cutoff    JSONB       NOT NULL,
    disclosure       VARCHAR(64) NOT NULL
                     CHECK (disclosure = 'HYPOTHETICAL_SCENARIO_NOT_BOOKED'),
    baseline_materialized BOOLEAN NOT NULL DEFAULT FALSE,
    baseline_line_count   BIGINT  NOT NULL DEFAULT 0
                     CHECK (baseline_line_count >= 0),
    row_version      BIGINT      NOT NULL DEFAULT 1
                     CHECK (row_version > 0),
    created_command_id UUID      NOT NULL,
    created_by       VARCHAR(128) NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (label <> '')
);
CREATE INDEX IF NOT EXISTS idx_simulation_scenarios_entity
    ON simulation_scenarios (entity_id, created_at DESC);

-- ---------------------------------------------------------------------------
-- simulation_journal_batches — one validated hypothetical journal. The
-- caller's `journal.post`-shaped payload is stored verbatim so promotion
-- re-issues byte-identical intent material; `total_*` are the validator's
-- proven-equal balance counters (functional currency).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS simulation_journal_batches (
    batch_id         UUID        PRIMARY KEY,
    scenario_id      UUID        NOT NULL
                     REFERENCES simulation_scenarios(scenario_id),
    entity_id        UUID        NOT NULL,
    book_id          UUID        NOT NULL,
    ordinal          INTEGER     NOT NULL CHECK (ordinal > 0),
    description      VARCHAR(2000) NOT NULL DEFAULT '',
    accounting_date  DATE        NOT NULL,
    functional_currency CHAR(3)  NOT NULL,
    journal_payload  JSONB       NOT NULL,
    total_debits     NUMERIC(28,4) NOT NULL,
    total_credits    NUMERIC(28,4) NOT NULL,
    line_count       INTEGER     NOT NULL CHECK (line_count > 0),
    status           VARCHAR(16) NOT NULL DEFAULT 'HYPOTHETICAL'
                     CHECK (status IN ('HYPOTHETICAL','PROMOTED')),
    disclosure       VARCHAR(64) NOT NULL
                     CHECK (disclosure = 'HYPOTHETICAL_SCENARIO_NOT_BOOKED'),
    row_version      BIGINT      NOT NULL DEFAULT 1
                     CHECK (row_version > 0),
    created_command_id UUID      NOT NULL,
    created_by       VARCHAR(128) NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (scenario_id, ordinal)
);
CREATE INDEX IF NOT EXISTS idx_simulation_batches_scenario
    ON simulation_journal_batches (scenario_id, status);

-- ---------------------------------------------------------------------------
-- simulation_journal_lines — append-only validated hypothetical lines.
-- `account_id` resolves through the SAME chart lookup the real posting
-- bridge uses; nothing here references or alters book_journal_lines.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS simulation_journal_lines (
    line_id          UUID        PRIMARY KEY,
    batch_id         UUID        NOT NULL
                     REFERENCES simulation_journal_batches(batch_id),
    scenario_id      UUID        NOT NULL
                     REFERENCES simulation_scenarios(scenario_id),
    book_id          UUID        NOT NULL,
    ordinal          INTEGER     NOT NULL CHECK (ordinal > 0),
    account_id       UUID        NOT NULL
                     REFERENCES chart_of_accounts(id),
    account_number   VARCHAR(31) NOT NULL,
    accounting_date  DATE        NOT NULL,
    debit_amount     NUMERIC(28,4) NOT NULL DEFAULT 0
                     CHECK (debit_amount >= 0),
    credit_amount    NUMERIC(28,4) NOT NULL DEFAULT 0
                     CHECK (credit_amount >= 0),
    currency         CHAR(3)     NOT NULL,
    functional_debit NUMERIC(28,4) NOT NULL,
    functional_credit NUMERIC(28,4) NOT NULL,
    functional_currency CHAR(3)  NOT NULL,
    dimension_set_id UUID,
    tax_snapshot     JSONB,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (batch_id, ordinal)
);
CREATE INDEX IF NOT EXISTS idx_simulation_lines_scenario
    ON simulation_journal_lines (scenario_id, account_id);

-- ---------------------------------------------------------------------------
-- simulation_baseline_lines — append-only materialization of the pinned
-- snapshot: each row copies one committed `book_journal_lines` fact whose
-- journal's `head_seq <= manifest.head` (and inside the manifest's
-- accounting window). `source_*` columns are provenance pointers into the
-- real tables — the copy is the isolation boundary: a scenario folds
-- ONLY against these rows, never re-selects live postings.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS simulation_baseline_lines (
    baseline_line_id UUID        PRIMARY KEY,
    scenario_id      UUID        NOT NULL
                     REFERENCES simulation_scenarios(scenario_id),
    book_id          UUID        NOT NULL,
    source_journal_id UUID       NOT NULL,
    source_head_seq  BIGINT      NOT NULL CHECK (source_head_seq >= 0),
    source_line_id   UUID        NOT NULL,
    ordinal          INTEGER     NOT NULL,
    account_id       UUID        NOT NULL,
    account_number   VARCHAR(31) NOT NULL,
    accounting_date  DATE        NOT NULL,
    debit_amount     NUMERIC(28,4) NOT NULL,
    credit_amount    NUMERIC(28,4) NOT NULL,
    currency         CHAR(3)     NOT NULL,
    functional_debit NUMERIC(28,4) NOT NULL,
    functional_credit NUMERIC(28,4) NOT NULL,
    functional_currency CHAR(3)  NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (scenario_id, source_line_id)
);
CREATE INDEX IF NOT EXISTS idx_simulation_baseline_scenario
    ON simulation_baseline_lines (scenario_id, account_id);

-- ---------------------------------------------------------------------------
-- simulation_runs — append-only bounded executions. The row lands once,
-- terminal: COMPLETED with a diff report, or PARKED with the resource
-- cap that tripped (`parked_reason`). `limits_snapshot` records the
-- ceilings actually enforced; `statement_timeout_ms` records the
-- database-side time cap applied for the run transaction.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS simulation_runs (
    run_id           UUID        PRIMARY KEY,
    scenario_id      UUID        NOT NULL
                     REFERENCES simulation_scenarios(scenario_id),
    run_seq          INTEGER     NOT NULL CHECK (run_seq > 0),
    status           VARCHAR(16) NOT NULL
                     CHECK (status IN ('COMPLETED','PARKED')),
    parked_reason    VARCHAR(255),
    limits_snapshot  JSONB       NOT NULL,
    baseline_line_count   BIGINT  NOT NULL DEFAULT 0,
    hypothetical_line_count BIGINT NOT NULL DEFAULT 0,
    batch_count      BIGINT      NOT NULL DEFAULT 0,
    statement_timeout_ms BIGINT,
    assumptions      JSONB       NOT NULL,
    source_cutoff    JSONB       NOT NULL,
    disclosure       VARCHAR(64) NOT NULL
                     CHECK (disclosure = 'HYPOTHETICAL_SCENARIO_NOT_BOOKED'),
    created_command_id UUID      NOT NULL,
    created_by       VARCHAR(128) NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (scenario_id, run_seq)
);
CREATE INDEX IF NOT EXISTS idx_simulation_runs_scenario
    ON simulation_runs (scenario_id, run_seq DESC);

-- ---------------------------------------------------------------------------
-- simulation_diff_reports — append-only per-run fold: per (account,
-- currency) baseline net vs scenario net and the delta. `diff` carries
-- the complete machine-readable picture.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS simulation_diff_reports (
    report_id        UUID        PRIMARY KEY,
    run_id           UUID        NOT NULL UNIQUE
                     REFERENCES simulation_runs(run_id),
    scenario_id      UUID        NOT NULL
                     REFERENCES simulation_scenarios(scenario_id),
    diff             JSONB       NOT NULL,
    assumptions      JSONB       NOT NULL,
    source_cutoff    JSONB       NOT NULL,
    disclosure       VARCHAR(64) NOT NULL
                     CHECK (disclosure = 'HYPOTHETICAL_SCENARIO_NOT_BOOKED'),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_simulation_diff_reports_scenario
    ON simulation_diff_reports (scenario_id, created_at DESC);

-- ---------------------------------------------------------------------------
-- simulation_proposals — append-only promotion ledger: which hypothetical
-- batch became which P10 approval. `payload` is the verbatim bound
-- material (the journal.post intent) so a reviewer sees exactly what the
-- approval binds. Nothing here writes to the books — promotion produces
-- proposals, the normal approval + command path decides what executes.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS simulation_proposals (
    proposal_id      UUID        PRIMARY KEY,
    scenario_id      UUID        NOT NULL
                     REFERENCES simulation_scenarios(scenario_id),
    batch_id         UUID        NOT NULL
                     REFERENCES simulation_journal_batches(batch_id),
    run_id           UUID        REFERENCES simulation_runs(run_id),
    approval_id      UUID        NOT NULL
                     REFERENCES approvals(approval_id),
    operation        VARCHAR(63) NOT NULL,
    contract_version INTEGER     NOT NULL,
    bound_digest     VARCHAR(64) NOT NULL,
    payload          JSONB       NOT NULL,
    disclosure       VARCHAR(64) NOT NULL
                     CHECK (disclosure = 'HYPOTHETICAL_SCENARIO_NOT_BOOKED'),
    created_command_id UUID      NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (batch_id, bound_digest)
);
CREATE INDEX IF NOT EXISTS idx_simulation_proposals_scenario
    ON simulation_proposals (scenario_id, created_at DESC);

-- ---------------------------------------------------------------------------
-- Storage-level isolation: while `app.simulation_run = 'on'` is in force
-- inside a scenario transaction, ANY write to an authoritative financial
-- table is rejected. Guarded surface = the ledger event store, the
-- legacy and book-aware projections, and the mutable domain state a
-- scenario could otherwise corrupt (books, fiscal calendar, chart).
-- Command substrate (receipts/effects/audit), approvals/work items, and
-- evidence objects are deliberately NOT guarded — real commands and
-- promotions legitimately write there.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION simulation_authoritative_write_guard() RETURNS trigger AS $$
BEGIN
    IF current_setting('app.simulation_run', true) = 'on' THEN
        RAISE EXCEPTION 'simulation_no_authoritative_write:%', TG_TABLE_NAME;
    END IF;
    RETURN COALESCE(NEW, OLD);
END;
$$ LANGUAGE plpgsql;

DO $$
DECLARE
    t TEXT;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'events', 'projected_ledger_entries',
        'book_journals', 'book_journal_lines', 'book_heads',
        'books', 'fiscal_years', 'fiscal_periods', 'book_calendar_guard',
        'chart_of_accounts'
    ] LOOP
        EXECUTE format(
            'DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON %I', t
        );
        EXECUTE format(
            'CREATE TRIGGER simulation_no_authoritative_write
             BEFORE INSERT OR UPDATE OR DELETE ON %I
             FOR EACH ROW EXECUTE FUNCTION simulation_authoritative_write_guard()', t
        );
    END LOOP;
END $$;

-- ---------------------------------------------------------------------------
-- Append-only guards — hypothetical lines, baseline lines, runs, reports
-- and proposals are recorded history; the mutable headers (scenarios,
-- batches) transition through row_version CAS instead.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION simulation_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END;
$$ LANGUAGE plpgsql;

DO $$
DECLARE
    t TEXT;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'simulation_journal_lines', 'simulation_baseline_lines',
        'simulation_runs', 'simulation_diff_reports', 'simulation_proposals'
    ] LOOP
        EXECUTE format(
            'DROP TRIGGER IF EXISTS simulation_no_update ON %I', t
        );
        EXECUTE format(
            'CREATE TRIGGER simulation_no_update BEFORE UPDATE ON %I
             FOR EACH ROW EXECUTE FUNCTION simulation_append_only()', t
        );
        EXECUTE format(
            'DROP TRIGGER IF EXISTS simulation_no_delete ON %I', t
        );
        EXECUTE format(
            'CREATE TRIGGER simulation_no_delete BEFORE DELETE ON %I
             FOR EACH ROW EXECUTE FUNCTION simulation_append_only()', t
        );
    END LOOP;
END $$;
