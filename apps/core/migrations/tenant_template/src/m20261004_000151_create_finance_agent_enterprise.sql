-- A03: controlled specialist-agent + automation profiles (tenant schema,
-- idempotent DDL — IF NOT EXISTS everywhere, no CREATE INDEX CONCURRENTLY,
-- no unguarded mutation of identity fields).
--
-- Four tables:
--   agent_automations      — typed durable automation definitions. The
--                            lifecycle is review-gated: rows are created
--                            NEEDS_REVIEW and become ACTIVE only through
--                            `activate` (and only when `mapping_status =
--                            'MAPPED'`); legacy imports whose semantics
--                            don't fully map land DISABLED+UNMAPPED and
--                            can never activate. Emissions are typed P08
--                            jobs (`agent.automation.run`), never a
--                            cron-string-into-the-void.
--   agent_eval_datasets    — approved eval fixtures; `provenance` accepts
--                            only SYNTHETIC_APPROVED / ANONYMIZED_APPROVED
--                            so production data is unrepresentable.
--   agent_eval_cases       — the dataset's scored cases (deterministic
--                            expectations in `spec`).
--   agent_eval_runs        — durable eval runs; every cap column is
--                            NOT NULL + >0 so an uncapped run cannot be
--                            expressed.
--
-- Guard triggers mirror sibling lanes: row_version CAS + frozen identity
-- on every table.

-- ---------------------------------------------------------------------------
-- agent_automations — typed durable automation definitions.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS agent_automations (
    automation_id   UUID PRIMARY KEY,
    tenant_id       UUID NOT NULL,
    entity_id       UUID NOT NULL,
    book_id         UUID,
    name            VARCHAR(128) NOT NULL,
    -- The declared agent profile the emitted jobs constrain themselves to.
    profile_id      VARCHAR(64) NOT NULL,
    -- The service-principal id the emitted job resolves at run time —
    -- authority re-resolves every run (FIN-008); the row pins WHO runs,
    -- never WHAT authority they gain.
    worker_principal_id UUID NOT NULL,
    schedule_kind   VARCHAR(16) NOT NULL
                    CHECK (schedule_kind IN ('ONCE','INTERVAL','NONE')),
    -- Typed schedule payload: ONCE {"at"}, INTERVAL {"every_secs",
    -- "anchor_at"?}, NONE {}. Never a cron string.
    schedule        JSONB NOT NULL DEFAULT '{}'::jsonb,
    action_kind     VARCHAR(16) NOT NULL
                    CHECK (action_kind IN ('NONE','TOOL_READ','TOOL_PREVIEW')),
    -- Typed action payload: TOOL_* {"tool_id","args","mode"?}.
    action          JSONB NOT NULL DEFAULT '{}'::jsonb,
    -- Whether emitted artifacts land on the approval path. 'NONE' is only
    -- meaningful for TOOL_READ (previews carry the bound-approval
    -- requirement by construction); enforced by the write path.
    approval_mode   VARCHAR(16) NOT NULL DEFAULT 'REQUIRED'
                    CHECK (approval_mode IN ('REQUIRED','NONE')),
    -- Emission budget — mandatory, bounded (0/unbounded is unwritable).
    max_runs        INT NOT NULL CHECK (max_runs > 0),
    runs_count      INT NOT NULL DEFAULT 0 CHECK (runs_count >= 0),
    run_seq         BIGINT NOT NULL DEFAULT 0 CHECK (run_seq >= 0),
    state           VARCHAR(16) NOT NULL DEFAULT 'NEEDS_REVIEW'
                    CHECK (state IN ('NEEDS_REVIEW','DISABLED','ACTIVE',
                                     'SUSPENDED','EXHAUSTED','CANCELLED')),
    mapping_status  VARCHAR(16) NOT NULL DEFAULT 'MAPPED'
                    CHECK (mapping_status IN ('MAPPED','UNMAPPED')),
    source          VARCHAR(16) NOT NULL DEFAULT 'NATIVE'
                    CHECK (source IN ('NATIVE','LEGACY_IMPORT')),
    -- The ai_automation_definitions row this was imported from (legacy
    -- imports only) — UNIQUE so a re-import answers the stored row.
    legacy_definition_id UUID,
    -- Why an import landed UNMAPPED — the reviewer-facing reason codes.
    import_report   JSONB NOT NULL DEFAULT '{}'::jsonb,
    next_due_at     TIMESTAMPTZ,
    last_job_id     UUID,
    cancel_requested BOOLEAN NOT NULL DEFAULT FALSE,
    row_version     BIGINT NOT NULL DEFAULT 1 CHECK (row_version > 0),
    created_utc     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   VARCHAR(64) NOT NULL,
    updated_utc     TIMESTAMPTZ,
    updated_by_kind VARCHAR(24),
    updated_by_id   VARCHAR(64),
    CONSTRAINT agent_automations_name_unique UNIQUE (entity_id, name)
);

CREATE UNIQUE INDEX IF NOT EXISTS agent_automations_legacy_source
    ON agent_automations (legacy_definition_id)
    WHERE legacy_definition_id IS NOT NULL;
-- The dispatch sweep's claim index.
CREATE INDEX IF NOT EXISTS agent_automations_due
    ON agent_automations (entity_id, state, next_due_at)
    WHERE state = 'ACTIVE' AND cancel_requested = FALSE;

-- ---------------------------------------------------------------------------
-- agent_eval_datasets / agent_eval_cases / agent_eval_runs — the §16.5
-- live-model quality-evaluation harness.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS agent_eval_datasets (
    dataset_id      UUID PRIMARY KEY,
    entity_id       UUID NOT NULL,
    name            VARCHAR(128) NOT NULL,
    -- The provenance CHECK is the first refusal layer: production-derived
    -- data is unrepresentable (the register path re-checks in code).
    provenance      VARCHAR(24) NOT NULL
                    CHECK (provenance IN ('SYNTHETIC_APPROVED',
                                          'ANONYMIZED_APPROVED')),
    fixture_hash    VARCHAR(128) NOT NULL,
    approved_by_kind VARCHAR(24) NOT NULL,
    approved_by_id  VARCHAR(64) NOT NULL,
    notes           VARCHAR(512) NOT NULL DEFAULT '',
    row_version     BIGINT NOT NULL DEFAULT 1 CHECK (row_version > 0),
    created_utc     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   VARCHAR(64) NOT NULL,
    CONSTRAINT agent_eval_datasets_name_unique UNIQUE (entity_id, name)
);

CREATE TABLE IF NOT EXISTS agent_eval_cases (
    case_id         UUID PRIMARY KEY,
    dataset_id      UUID NOT NULL
                    REFERENCES agent_eval_datasets ON DELETE RESTRICT,
    entity_id       UUID NOT NULL,
    case_key        VARCHAR(64) NOT NULL,
    kind            VARCHAR(16) NOT NULL
                    CHECK (kind IN ('QA','ADVERSARIAL','UNSUPPORTED',
                                    'EVIDENCE')),
    spec            JSONB NOT NULL,
    row_version     BIGINT NOT NULL DEFAULT 1 CHECK (row_version > 0),
    created_utc     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT agent_eval_cases_key_unique UNIQUE (dataset_id, case_key)
);

CREATE INDEX IF NOT EXISTS agent_eval_cases_dataset
    ON agent_eval_cases (dataset_id, case_key);

CREATE TABLE IF NOT EXISTS agent_eval_runs (
    run_id          UUID PRIMARY KEY,
    entity_id       UUID NOT NULL,
    dataset_id      UUID NOT NULL
                    REFERENCES agent_eval_datasets ON DELETE RESTRICT,
    profile_id      VARCHAR(64),
    provider        VARCHAR(64) NOT NULL,
    model           VARCHAR(128) NOT NULL,
    -- Mandatory spend envelope — NOT NULL + >0 makes an uncapped run
    -- unexpressible (§16.5 cost caps).
    max_cost_micros BIGINT NOT NULL CHECK (max_cost_micros > 0),
    max_tokens      BIGINT NOT NULL CHECK (max_tokens > 0),
    max_cases       INT NOT NULL CHECK (max_cases > 0),
    state           VARCHAR(20) NOT NULL DEFAULT 'QUEUED'
                    CHECK (state IN ('QUEUED','RUNNING','COMPLETED',
                                     'BUDGET_EXHAUSTED','CANCELLED',
                                     'FAILED')),
    cost_micros     BIGINT NOT NULL DEFAULT 0 CHECK (cost_micros >= 0),
    tokens          BIGINT NOT NULL DEFAULT 0 CHECK (tokens >= 0),
    cases_scored    INT NOT NULL DEFAULT 0,
    cases_passed    INT NOT NULL DEFAULT 0,
    unsupported_claims INT NOT NULL DEFAULT 0,
    summary         JSONB NOT NULL DEFAULT '{}'::jsonb,
    job_id          UUID,
    row_version     BIGINT NOT NULL DEFAULT 1 CHECK (row_version > 0),
    created_utc     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   VARCHAR(64) NOT NULL,
    started_utc     TIMESTAMPTZ,
    finished_utc    TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS agent_eval_runs_dataset
    ON agent_eval_runs (dataset_id, state);

-- ---------------------------------------------------------------------------
-- Row guards: frozen identity + row_version CAS, mirroring the sibling
-- lanes (control_definitions_guard et al).
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION agent_automations_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.automation_id IS DISTINCT FROM OLD.automation_id
       OR NEW.tenant_id IS DISTINCT FROM OLD.tenant_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.legacy_definition_id IS DISTINCT FROM OLD.legacy_definition_id
       OR NEW.created_utc IS DISTINCT FROM OLD.created_utc
       OR NEW.created_by_kind IS DISTINCT FROM OLD.created_by_kind
       OR NEW.created_by_id IS DISTINCT FROM OLD.created_by_id THEN
        RAISE EXCEPTION 'frozen_field_violation:agent_automations';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:agent_automations';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS agent_automations_guard ON agent_automations;
CREATE TRIGGER agent_automations_guard BEFORE UPDATE ON agent_automations
    FOR EACH ROW EXECUTE FUNCTION agent_automations_guard();

CREATE OR REPLACE FUNCTION agent_eval_datasets_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.dataset_id IS DISTINCT FROM OLD.dataset_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.provenance IS DISTINCT FROM OLD.provenance
       OR NEW.fixture_hash IS DISTINCT FROM OLD.fixture_hash
       OR NEW.created_utc IS DISTINCT FROM OLD.created_utc
       OR NEW.created_by_kind IS DISTINCT FROM OLD.created_by_kind
       OR NEW.created_by_id IS DISTINCT FROM OLD.created_by_id THEN
        RAISE EXCEPTION 'frozen_field_violation:agent_eval_datasets';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:agent_eval_datasets';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS agent_eval_datasets_guard ON agent_eval_datasets;
CREATE TRIGGER agent_eval_datasets_guard BEFORE UPDATE ON agent_eval_datasets
    FOR EACH ROW EXECUTE FUNCTION agent_eval_datasets_guard();

CREATE OR REPLACE FUNCTION agent_eval_cases_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.case_id IS DISTINCT FROM OLD.case_id
       OR NEW.dataset_id IS DISTINCT FROM OLD.dataset_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.case_key IS DISTINCT FROM OLD.case_key
       OR NEW.created_utc IS DISTINCT FROM OLD.created_utc THEN
        RAISE EXCEPTION 'frozen_field_violation:agent_eval_cases';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:agent_eval_cases';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS agent_eval_cases_guard ON agent_eval_cases;
CREATE TRIGGER agent_eval_cases_guard BEFORE UPDATE ON agent_eval_cases
    FOR EACH ROW EXECUTE FUNCTION agent_eval_cases_guard();

CREATE OR REPLACE FUNCTION agent_eval_runs_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.run_id IS DISTINCT FROM OLD.run_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.dataset_id IS DISTINCT FROM OLD.dataset_id
       OR NEW.created_utc IS DISTINCT FROM OLD.created_utc
       OR NEW.created_by_kind IS DISTINCT FROM OLD.created_by_kind
       OR NEW.created_by_id IS DISTINCT FROM OLD.created_by_id THEN
        RAISE EXCEPTION 'frozen_field_violation:agent_eval_runs';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:agent_eval_runs';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS agent_eval_runs_guard ON agent_eval_runs;
CREATE TRIGGER agent_eval_runs_guard BEFORE UPDATE ON agent_eval_runs
    FOR EACH ROW EXECUTE FUNCTION agent_eval_runs_guard();
