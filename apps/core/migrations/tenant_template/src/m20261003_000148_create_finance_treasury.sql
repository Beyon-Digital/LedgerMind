-- X02: treasury positions + clearly separated cash forecasting (tenant
-- schema, idempotent DDL — IF NOT EXISTS, no CREATE INDEX CONCURRENTLY,
-- VARCHAR + CHECK vocabulary, no new enum types).
--
-- Five tables + one append-only event log:
--   treasury_cash_accounts        — DECLARED cash mappings (role, currency,
--                                   declared restricted portion). Never
--                                   inferred from account names. Rows are
--                                   append-only revisions — the latest
--                                   revision of a cash_key is its state,
--                                   so snapshot reads are faithful by
--                                   construction (no mutable header).
--   treasury_assumptions          — typed explicit forecast assumptions
--                                   (debt/interest, tax, intercompany,
--                                   expected flows). Same revision chain.
--   treasury_forecast_runs        — append-only persisted forecasts: the
--                                   deterministic 13-week fold plus its
--                                   manifest (cutoff, source watermarks,
--                                   freshness, fx provenance, digests).
--   treasury_forecast_lines       — per-week measure rows of a run.
--   treasury_scenario_evaluations — SEPARATE uncertainty model store.
--                                   Scenario output never blends into the
--                                   deterministic run and carries a CHECK-
--                                   enforced no-guarantee disclosure.
--   treasury_suggestions (+events)— cash-movement suggestions that become
--                                   NORMAL C05 payment intents under a
--                                   confirmed-funds cover check. Treasury
--                                   never moves money itself.
--
-- Guard triggers mirror sibling lanes: strictly append-only on the
-- revision/artifact/event tables, frozen identity + row_version CAS on
-- the mutable suggestion header.

-- ---------------------------------------------------------------------------
-- treasury_cash_accounts — append-only declaration revisions. A cash account
-- is treasury-visible only once declared here (§8.4: account semantics come
-- from validated role mappings, never from names). `restricted_amount` is
-- the declared held-back portion of the account's balance — available funds
-- are book balance minus declared restricted, never net of scheduled or
-- expected flows.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS treasury_cash_accounts (
    cash_account_id  UUID PRIMARY KEY,
    entity_id        UUID NOT NULL,
    book_id          UUID NOT NULL REFERENCES books (id),
    -- Stable caller-facing key for the mapping; revisions supersede under
    -- it (re-key via a new declaration).
    cash_key         VARCHAR(63) NOT NULL,
    revision         INTEGER NOT NULL CHECK (revision > 0),
    supersedes       UUID,
    account_id       UUID NOT NULL REFERENCES chart_of_accounts (id),
    bank_account_id  UUID REFERENCES bank_accounts (bank_account_id),
    role             VARCHAR(16) NOT NULL
                     CHECK (role IN ('OPERATING_CASH','RESTRICTED_CASH','CLEARING')),
    currency         CHAR(3) NOT NULL,
    restricted_amount NUMERIC(28,4) NOT NULL DEFAULT 0
                     CHECK (restricted_amount >= 0),
    restricted_reason VARCHAR(255),
    status           VARCHAR(10) NOT NULL
                     CHECK (status IN ('ACTIVE','SUSPENDED')),
    created_command_id UUID NOT NULL,
    created_by       VARCHAR(128) NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, book_id, cash_key, revision)
);
CREATE INDEX IF NOT EXISTS idx_treasury_cash_accounts_latest
    ON treasury_cash_accounts (entity_id, book_id, cash_key, revision DESC);
CREATE INDEX IF NOT EXISTS idx_treasury_cash_accounts_account
    ON treasury_cash_accounts (entity_id, book_id, account_id);

-- ---------------------------------------------------------------------------
-- treasury_assumptions — the explicit-assumptions input channel. Debt /
-- interest schedules, tax obligations, intercompany plans and expected
-- flows that have no operational table arrive ONLY here — a forecast never
-- invents inputs. `source_as_of` is the as-of date of the external source
-- the assumption represents; it is the freshness watermark for this source.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS treasury_assumptions (
    assumption_id    UUID NOT NULL,
    revision         INTEGER NOT NULL CHECK (revision > 0),
    entity_id        UUID NOT NULL,
    book_id          UUID NOT NULL REFERENCES books (id),
    kind             VARCHAR(18) NOT NULL
                     CHECK (kind IN ('EXPECTED_INFLOW','EXPECTED_OUTFLOW',
                                     'DEBT_SERVICE','TAX_OBLIGATION',
                                     'INTERCOMPANY_IN','INTERCOMPANY_OUT')),
    amount           NUMERIC(28,4) NOT NULL CHECK (amount > 0),
    currency         CHAR(3) NOT NULL,
    expected_date    DATE NOT NULL,
    source_label     VARCHAR(128) NOT NULL,
    source_as_of     DATE NOT NULL,
    party_id         UUID REFERENCES parties (party_id),
    note             VARCHAR(255),
    status           VARCHAR(10) NOT NULL
                     CHECK (status IN ('ACTIVE','WITHDRAWN')),
    created_command_id UUID NOT NULL,
    created_by       VARCHAR(128) NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (assumption_id, revision)
);
CREATE INDEX IF NOT EXISTS idx_treasury_assumptions_latest
    ON treasury_assumptions (entity_id, book_id, assumption_id, revision DESC);

-- ---------------------------------------------------------------------------
-- treasury_forecast_runs — persisted deterministic forecasts. Every run is
-- an immutable artifact: the recorded cutoff + snapshot, per-source
-- watermarks and freshness verdicts, the registered assumptions applied,
-- fx provenance, unconverted disclosures, and the canonical input /
-- projection digests that let a replay reproduce the projection byte-
-- exactly.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS treasury_forecast_runs (
    forecast_run_id  UUID PRIMARY KEY,
    entity_id        UUID NOT NULL,
    book_id          UUID NOT NULL REFERENCES books (id),
    forecast_kind    VARCHAR(24) NOT NULL
                     CHECK (forecast_kind IN ('DETERMINISTIC_13W')),
    as_of            DATE NOT NULL,
    horizon_weeks    INTEGER NOT NULL CHECK (horizon_weeks BETWEEN 1 AND 52),
    functional_currency CHAR(3) NOT NULL,
    read_at          TIMESTAMPTZ NOT NULL,
    snapshot         VARCHAR(64) NOT NULL,
    source_max_age_secs BIGINT NOT NULL,
    inputs_digest    CHAR(64) NOT NULL,
    projection_digest CHAR(64) NOT NULL,
    inputs_manifest  JSONB NOT NULL,
    source_manifest  JSONB NOT NULL,
    assumptions      JSONB NOT NULL,
    fx_provenance    JSONB NOT NULL DEFAULT '[]'::jsonb,
    unconverted      JSONB NOT NULL DEFAULT '[]'::jsonb,
    confidence       JSONB NOT NULL,
    opening          JSONB NOT NULL,
    stale_sources    BOOLEAN NOT NULL DEFAULT FALSE,
    notes            TEXT,
    created_command_id UUID NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_treasury_forecast_runs_book
    ON treasury_forecast_runs (entity_id, book_id, as_of DESC, created_at DESC);

-- ---------------------------------------------------------------------------
-- treasury_forecast_lines — per-week measures of one run. `measure` is the
-- state axis: OPEN_CONFIRMED (week-0 opening), SCHEDULED_IN/_OUT (approved
-- commitments), EXPECTED_IN/_OUT (receivable/payable/assumption folds;
-- the overdue subset of week-0 EXPECTED_IN travels in that row's
-- detail.overdue_* — never its own measure), FLOOR_CLOSE (confirmed +
-- scheduled only — the floor a spending decision may stand on),
-- PROJECTED_CLOSE (floor + expected — a projection, never funds).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS treasury_forecast_lines (
    line_id          UUID PRIMARY KEY,
    forecast_run_id  UUID NOT NULL REFERENCES treasury_forecast_runs (forecast_run_id),
    entity_id        UUID NOT NULL,
    week_index       INTEGER NOT NULL CHECK (week_index >= 0 AND week_index < 52),
    week_start       DATE NOT NULL,
    week_end         DATE NOT NULL,
    measure          VARCHAR(16) NOT NULL
                     CHECK (measure IN ('OPEN_CONFIRMED','SCHEDULED_IN','SCHEDULED_OUT',
                                        'EXPECTED_IN','EXPECTED_OUT',
                                        'FLOOR_CLOSE','PROJECTED_CLOSE')),
    amount           NUMERIC(28,4) NOT NULL,
    currency         CHAR(3) NOT NULL,
    source_count     INTEGER NOT NULL DEFAULT 0,
    detail           JSONB NOT NULL DEFAULT '{}'::jsonb,
    UNIQUE (forecast_run_id, week_index, measure)
);
CREATE INDEX IF NOT EXISTS idx_treasury_forecast_lines_run
    ON treasury_forecast_lines (forecast_run_id, week_index, measure);

-- ---------------------------------------------------------------------------
-- treasury_scenario_evaluations — the SEPARATE uncertainty model. A scenario
-- perturbs a base deterministic run through declared parameters; its result
-- is stored here, labeled, and never written into forecast lines. The CHECK
-- pins the disclosure vocabulary so a scenario row can never claim to be a
-- cash guarantee — it is an uncalibrated estimate, always.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS treasury_scenario_evaluations (
    evaluation_id    UUID PRIMARY KEY,
    entity_id        UUID NOT NULL,
    book_id          UUID NOT NULL REFERENCES books (id),
    base_run_id      UUID NOT NULL REFERENCES treasury_forecast_runs (forecast_run_id),
    model_kind       VARCHAR(40) NOT NULL
                     CHECK (model_kind IN ('SCENARIO_DETERMINISTIC_OVERLAY')),
    model_params     JSONB NOT NULL,
    label            VARCHAR(128) NOT NULL DEFAULT '',
    calibrated       BOOLEAN NOT NULL DEFAULT FALSE CHECK (calibrated = FALSE),
    disclosure       VARCHAR(64) NOT NULL DEFAULT 'UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE'
                     CHECK (disclosure = 'UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE'),
    result           JSONB NOT NULL,
    created_command_id UUID NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_treasury_scenario_evaluations_base
    ON treasury_scenario_evaluations (entity_id, book_id, base_run_id);

-- ---------------------------------------------------------------------------
-- treasury_suggestions — the bridge to money movement. A suggestion carries
-- the intent material (targets, beneficiary, funding account, value date)
-- plus the cover it claims; `apply` re-verifies the cover at decision time
-- and routes through settlements::intents::prepare — a normal C05 intent
-- with its own bound approval. No treasury path releases or records money.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS treasury_suggestions (
    suggestion_id    UUID PRIMARY KEY,
    entity_id        UUID NOT NULL,
    book_id          UUID NOT NULL REFERENCES books (id),
    kind             VARCHAR(24) NOT NULL
                     CHECK (kind IN ('SCHEDULE_PAYMENT','FUND_DEFICIT_PREP',
                                     'ACCELERATE_RECEIPT')),
    status           VARCHAR(16) NOT NULL
                     CHECK (status IN ('PROPOSED','INTENT_CREATED','DENIED','CANCELLED')),
    forecast_run_id  UUID REFERENCES treasury_forecast_runs (forecast_run_id),
    party_id         UUID NOT NULL REFERENCES parties (party_id),
    beneficiary_id   UUID NOT NULL,
    funding_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    value_date       DATE NOT NULL,
    currency         CHAR(3) NOT NULL,
    targets          JSONB NOT NULL,
    amount           NUMERIC(28,4) NOT NULL CHECK (amount > 0),
    rationale        JSONB NOT NULL DEFAULT '{}'::jsonb,
    cover_check      JSONB,
    intent_id        UUID REFERENCES payment_intents (intent_id),
    approval_id      UUID,
    denial           JSONB,
    note             VARCHAR(255),
    created_command_id UUID NOT NULL,
    created_by       VARCHAR(128) NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version      BIGINT NOT NULL DEFAULT 1 CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_treasury_suggestions_book
    ON treasury_suggestions (entity_id, book_id, status);
CREATE INDEX IF NOT EXISTS idx_treasury_suggestions_run
    ON treasury_suggestions (entity_id, book_id, forecast_run_id);

-- ---------------------------------------------------------------------------
-- treasury_suggestion_events — append-only transition log per suggestion.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS treasury_suggestion_events (
    event_id         UUID PRIMARY KEY,
    entity_id        UUID NOT NULL,
    suggestion_id    UUID NOT NULL REFERENCES treasury_suggestions (suggestion_id),
    seq              BIGINT NOT NULL,
    kind             VARCHAR(16) NOT NULL
                     CHECK (kind IN ('PROPOSED','INTENT_CREATED','DENIED','CANCELLED')),
    detail           JSONB NOT NULL DEFAULT '{}'::jsonb,
    command_id       UUID NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (suggestion_id, seq)
);
CREATE INDEX IF NOT EXISTS idx_treasury_suggestion_events_suggestion
    ON treasury_suggestion_events (suggestion_id, seq);

-- ---------------------------------------------------------------------------
-- Guards: revision chains, forecast artifacts and events are strictly
-- append-only; the suggestion header gets frozen identity + row_version CAS.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION tr_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:treasury';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS tr_cash_accounts_no_update ON treasury_cash_accounts;
CREATE TRIGGER tr_cash_accounts_no_update BEFORE UPDATE ON treasury_cash_accounts
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();
DROP TRIGGER IF EXISTS tr_cash_accounts_no_delete ON treasury_cash_accounts;
CREATE TRIGGER tr_cash_accounts_no_delete BEFORE DELETE ON treasury_cash_accounts
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();

DROP TRIGGER IF EXISTS tr_assumptions_no_update ON treasury_assumptions;
CREATE TRIGGER tr_assumptions_no_update BEFORE UPDATE ON treasury_assumptions
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();
DROP TRIGGER IF EXISTS tr_assumptions_no_delete ON treasury_assumptions;
CREATE TRIGGER tr_assumptions_no_delete BEFORE DELETE ON treasury_assumptions
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();

DROP TRIGGER IF EXISTS tr_forecast_runs_no_update ON treasury_forecast_runs;
CREATE TRIGGER tr_forecast_runs_no_update BEFORE UPDATE ON treasury_forecast_runs
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();
DROP TRIGGER IF EXISTS tr_forecast_runs_no_delete ON treasury_forecast_runs;
CREATE TRIGGER tr_forecast_runs_no_delete BEFORE DELETE ON treasury_forecast_runs
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();

DROP TRIGGER IF EXISTS tr_forecast_lines_no_update ON treasury_forecast_lines;
CREATE TRIGGER tr_forecast_lines_no_update BEFORE UPDATE ON treasury_forecast_lines
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();
DROP TRIGGER IF EXISTS tr_forecast_lines_no_delete ON treasury_forecast_lines;
CREATE TRIGGER tr_forecast_lines_no_delete BEFORE DELETE ON treasury_forecast_lines
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();

DROP TRIGGER IF EXISTS tr_scenario_evaluations_no_update ON treasury_scenario_evaluations;
CREATE TRIGGER tr_scenario_evaluations_no_update BEFORE UPDATE ON treasury_scenario_evaluations
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();
DROP TRIGGER IF EXISTS tr_scenario_evaluations_no_delete ON treasury_scenario_evaluations;
CREATE TRIGGER tr_scenario_evaluations_no_delete BEFORE DELETE ON treasury_scenario_evaluations
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();

DROP TRIGGER IF EXISTS tr_suggestion_events_no_update ON treasury_suggestion_events;
CREATE TRIGGER tr_suggestion_events_no_update BEFORE UPDATE ON treasury_suggestion_events
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();
DROP TRIGGER IF EXISTS tr_suggestion_events_no_delete ON treasury_suggestion_events;
CREATE TRIGGER tr_suggestion_events_no_delete BEFORE DELETE ON treasury_suggestion_events
    FOR EACH ROW EXECUTE FUNCTION tr_append_only();

CREATE OR REPLACE FUNCTION tr_suggestions_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.suggestion_id IS DISTINCT FROM OLD.suggestion_id
       OR NEW.entity_id    IS DISTINCT FROM OLD.entity_id
       OR NEW.book_id      IS DISTINCT FROM OLD.book_id
       OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
       OR NEW.created_by   IS DISTINCT FROM OLD.created_by
       OR NEW.created_at   IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field_violation:treasury_suggestions';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:treasury_suggestions';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS tr_suggestions_guard ON treasury_suggestions;
CREATE TRIGGER tr_suggestions_guard BEFORE UPDATE ON treasury_suggestions
    FOR EACH ROW EXECUTE FUNCTION tr_suggestions_guard();
