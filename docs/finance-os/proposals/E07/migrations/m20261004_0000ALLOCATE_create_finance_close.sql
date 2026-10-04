-- E07 close/reopen domain — tenant-schema DDL for period-close
-- orchestration (handoff §5.4 lock protocol, §14.7 close definitions).
--
-- Idempotent: every statement is CREATE TABLE IF NOT EXISTS /
-- CREATE INDEX IF NOT EXISTS / CREATE OR REPLACE FUNCTION /
-- DROP TRIGGER IF EXISTS + CREATE TRIGGER. Application order in the
-- tenant template is fixed by the allocated migration id.
--
-- Truth model:
--   * close_definitions + close_definition_checks — versioned close
--     contracts (prerequisites, hard/soft checks, accountable owner,
--     exception policy, signoff quorum). Definition rows are mutable
--     under row_version CAS; check rows are immutable per version.
--   * close_runs — one OPEN run per (book, period); the orchestration
--     aggregate. COMMITTED/REOPENED transitions + write-once stamps.
--   * close_readiness_snapshots + close_readiness_results — append-only
--     per-check verdicts with deterministic source-version tokens.
--     Readiness is a SET of results, never a percentage.
--   * close_signoffs + close_run_evidence — append-only attestations
--     bound to a snapshot + evidence bindings bound to a run.
--   * close_invalidations — the reopen ledger: dependent snapshots /
--     reports / the period mark, recorded as facts (never an UPDATE on
--     append-only sources such as temporal_snapshot_manifests).
--   * close_period_epochs — the per-(book, period) close/reopen
--     watermarks dependent readers compare against.

CREATE TABLE IF NOT EXISTS close_definitions (
    definition_id       UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    book_id             UUID NOT NULL REFERENCES books (id),
    code                VARCHAR(64) NOT NULL,
    name                VARCHAR(255) NOT NULL,
    -- Accountable owner — the role/principal label that must answer for
    -- the close (display + routing; capabilities gate the commands).
    owner               VARCHAR(128) NOT NULL,
    required_signoffs   INTEGER NOT NULL DEFAULT 0,
    -- Acceptable-exception policy, e.g. {"waive_soft": true} — a soft
    -- check marked waivable may pass with a recorded waiver note.
    exception_policy    JSONB NOT NULL DEFAULT '{}'::jsonb,
    status              VARCHAR(12) NOT NULL DEFAULT 'DRAFT',
    version             INTEGER NOT NULL DEFAULT 1,
    created_command_id  UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, book_id, code),
    CHECK (status IN ('DRAFT', 'ACTIVE', 'RETIRED')),
    CHECK (required_signoffs >= 0),
    CHECK (version > 0),
    CHECK (row_version > 0)
);

-- Per-version check rows — a revise appends a new set under the bumped
-- definition_version; past versions stay immutable and attestable.
CREATE TABLE IF NOT EXISTS close_definition_checks (
    definition_id       UUID NOT NULL REFERENCES close_definitions (definition_id),
    definition_version  INTEGER NOT NULL,
    check_key           VARCHAR(64) NOT NULL,
    ordinal             INTEGER NOT NULL,
    kind                VARCHAR(32) NOT NULL,
    level               VARCHAR(8) NOT NULL,
    params              JSONB NOT NULL DEFAULT '{}'::jsonb,
    evidence_required   BOOLEAN NOT NULL DEFAULT FALSE,
    waivable            BOOLEAN NOT NULL DEFAULT FALSE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (definition_id, definition_version, check_key),
    CHECK (ordinal > 0),
    CHECK (definition_version > 0),
    CHECK (level IN ('HARD', 'SOFT')),
    CHECK (kind IN (
        'AR_AP_CONTROL_TIE_OUT', 'BANK_RECONCILIATION',
        'INVENTORY_GL_TIE_OUT', 'SUSPENSE_REVIEW', 'SCHEDULED_POSTINGS',
        'INTERCOMPANY_BALANCE', 'CONTROL_FINDINGS', 'OPEN_WORK_ITEMS'))
);
CREATE INDEX IF NOT EXISTS idx_close_def_checks_def
    ON close_definition_checks (definition_id, definition_version, ordinal);

CREATE TABLE IF NOT EXISTS close_runs (
    run_id              UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    book_id             UUID NOT NULL REFERENCES books (id),
    fiscal_period_id    UUID NOT NULL REFERENCES fiscal_periods (id),
    definition_id       UUID NOT NULL REFERENCES close_definitions (definition_id),
    -- The definition version this run attests — pinned at open.
    definition_version  INTEGER NOT NULL,
    status              VARCHAR(12) NOT NULL DEFAULT 'OPEN',
    -- Write-once close-out stamps.
    commit_snapshot_id  UUID,
    committed_command_id UUID,
    committed_at        TIMESTAMPTZ,
    -- Write-once reopen stamps (a committed run whose period reopened).
    reopened_command_id UUID,
    reopened_at         TIMESTAMPTZ,
    reopen_reason       TEXT,
    created_command_id  UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    CHECK (status IN ('OPEN', 'COMMITTED', 'REOPENED')),
    CHECK (definition_version > 0),
    CHECK (row_version > 0)
);
-- One in-flight close per (book, period) — enforced structurally.
CREATE UNIQUE INDEX IF NOT EXISTS close_runs_one_open
    ON close_runs (book_id, fiscal_period_id) WHERE status = 'OPEN';
CREATE INDEX IF NOT EXISTS idx_close_runs_period
    ON close_runs (fiscal_period_id, status);
CREATE INDEX IF NOT EXISTS idx_close_runs_book
    ON close_runs (book_id, status);

CREATE TABLE IF NOT EXISTS close_readiness_snapshots (
    snapshot_id         UUID PRIMARY KEY,
    run_id              UUID NOT NULL REFERENCES close_runs (run_id),
    definition_version  INTEGER NOT NULL,
    -- The commit watermark observed at evaluation — the book-level
    -- source version the whole snapshot pins to.
    book_head           BIGINT NOT NULL,
    for_commit          BOOLEAN NOT NULL DEFAULT FALSE,
    evaluator_kind      VARCHAR(24) NOT NULL,
    evaluator_id        UUID NOT NULL,
    command_id          UUID NOT NULL,
    evaluated_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (book_head >= 0),
    CHECK (definition_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_close_snapshots_run
    ON close_readiness_snapshots (run_id, evaluated_at);

-- Per-check verdict + the data-derived source-version token it
-- evaluated. Verdict STALE is never stored — staleness is DERIVED at
-- read by recomputing the token and comparing to what was recorded.
CREATE TABLE IF NOT EXISTS close_readiness_results (
    snapshot_id         UUID NOT NULL
                        REFERENCES close_readiness_snapshots (snapshot_id),
    check_key           VARCHAR(64) NOT NULL,
    level               VARCHAR(8) NOT NULL,
    kind                VARCHAR(32) NOT NULL,
    verdict             VARCHAR(12) NOT NULL,
    source_version      JSONB NOT NULL,
    detail              JSONB NOT NULL DEFAULT '{}'::jsonb,
    evaluated_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (snapshot_id, check_key),
    CHECK (level IN ('HARD', 'SOFT')),
    CHECK (verdict IN ('PASS', 'FAIL', 'WAIVED', 'UNAVAILABLE'))
);
CREATE INDEX IF NOT EXISTS idx_close_results_snapshot
    ON close_readiness_results (snapshot_id);

CREATE TABLE IF NOT EXISTS close_signoffs (
    signoff_id          UUID PRIMARY KEY,
    run_id              UUID NOT NULL REFERENCES close_runs (run_id),
    -- The readiness snapshot this attestation binds.
    snapshot_id         UUID NOT NULL
                        REFERENCES close_readiness_snapshots (snapshot_id),
    role                VARCHAR(64) NOT NULL,
    note                TEXT,
    principal_kind      VARCHAR(24) NOT NULL,
    principal_id        UUID NOT NULL,
    command_id          UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (run_id, snapshot_id, principal_id, role)
);
CREATE INDEX IF NOT EXISTS idx_close_signoffs_run
    ON close_signoffs (run_id, snapshot_id);

-- Evidence bindings for the run — check_key NULL satisfies the
-- run-level evidence requirement. The P9 evidence_links edge (into the
-- attach command's receipt) is appended in the same UoW.
CREATE TABLE IF NOT EXISTS close_run_evidence (
    run_id              UUID NOT NULL REFERENCES close_runs (run_id),
    evidence_id         UUID NOT NULL,
    check_key           VARCHAR(64),
    link_kind           VARCHAR(16) NOT NULL DEFAULT 'SUPPORTING',
    asserted_by_kind    VARCHAR(24) NOT NULL,
    asserted_by_id      UUID NOT NULL,
    command_id          UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (run_id, evidence_id),
    CHECK (link_kind IN ('SUPPORTING', 'DERIVED_FROM', 'APPROVED_BY', 'SUPERSEDES'))
);
CREATE INDEX IF NOT EXISTS idx_close_run_evidence_run
    ON close_run_evidence (run_id);

-- Reopen invalidation ledger — one row per invalidated dependent
-- surface. READINESS_SNAPSHOT rows name close_readiness_snapshots;
-- REPORT_SNAPSHOT rows name source-versioned reports (e.g.
-- temporal_snapshot_manifests rows whose window intersects the
-- reopened period); PERIOD_MARK names the period itself.
CREATE TABLE IF NOT EXISTS close_invalidations (
    invalidation_id     UUID PRIMARY KEY,
    entity_id           UUID NOT NULL,
    book_id             UUID NOT NULL,
    fiscal_period_id    UUID NOT NULL,
    subject_kind        VARCHAR(24) NOT NULL,
    subject_id          VARCHAR(128) NOT NULL,
    reopen_command_id   UUID NOT NULL,
    reason              TEXT,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (subject_kind IN (
        'READINESS_SNAPSHOT', 'REPORT_SNAPSHOT', 'PERIOD_MARK'))
);
CREATE INDEX IF NOT EXISTS idx_close_invalidations_period
    ON close_invalidations (fiscal_period_id, subject_kind);
CREATE INDEX IF NOT EXISTS idx_close_invalidations_subject
    ON close_invalidations (subject_kind, subject_id);

CREATE TABLE IF NOT EXISTS close_period_epochs (
    book_id             UUID NOT NULL REFERENCES books (id),
    fiscal_period_id    UUID NOT NULL REFERENCES fiscal_periods (id),
    -- Completed close-commit count — dependent readers pin to it.
    close_epoch         BIGINT NOT NULL DEFAULT 0,
    -- Reopen count — reports/snapshots built under an older epoch are
    -- stale by definition (compare-and-flag, never silently reuse).
    reopen_epoch        BIGINT NOT NULL DEFAULT 0,
    last_close_command_id   UUID,
    last_reopen_command_id  UUID,
    closed_at           TIMESTAMPTZ,
    reopened_at         TIMESTAMPTZ,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    PRIMARY KEY (book_id, fiscal_period_id),
    CHECK (close_epoch >= 0),
    CHECK (reopen_epoch >= 0),
    CHECK (row_version > 0)
);

-- ---------------------------------------------------------------------------
-- Append-only guards — snapshots, results, signoffs, evidence bindings
-- and the invalidation ledger are facts: written once, never mutated.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION close_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'close-domain rows are append-only facts';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS close_snapshots_append_only ON close_readiness_snapshots;
CREATE TRIGGER close_snapshots_append_only
    BEFORE UPDATE OR DELETE ON close_readiness_snapshots
    FOR EACH ROW EXECUTE FUNCTION close_append_only();

DROP TRIGGER IF EXISTS close_results_append_only ON close_readiness_results;
CREATE TRIGGER close_results_append_only
    BEFORE UPDATE OR DELETE ON close_readiness_results
    FOR EACH ROW EXECUTE FUNCTION close_append_only();

DROP TRIGGER IF EXISTS close_signoffs_append_only ON close_signoffs;
CREATE TRIGGER close_signoffs_append_only
    BEFORE UPDATE OR DELETE ON close_signoffs
    FOR EACH ROW EXECUTE FUNCTION close_append_only();

DROP TRIGGER IF EXISTS close_run_evidence_append_only ON close_run_evidence;
CREATE TRIGGER close_run_evidence_append_only
    BEFORE UPDATE OR DELETE ON close_run_evidence
    FOR EACH ROW EXECUTE FUNCTION close_append_only();

DROP TRIGGER IF EXISTS close_invalidations_append_only ON close_invalidations;
CREATE TRIGGER close_invalidations_append_only
    BEFORE UPDATE OR DELETE ON close_invalidations
    FOR EACH ROW EXECUTE FUNCTION close_append_only();

DROP TRIGGER IF EXISTS close_def_checks_append_only ON close_definition_checks;
CREATE TRIGGER close_def_checks_append_only
    BEFORE UPDATE OR DELETE ON close_definition_checks
    FOR EACH ROW EXECUTE FUNCTION close_append_only();

-- ---------------------------------------------------------------------------
-- Mutable-row guards: row_version CAS + immutable identity cols +
-- forward-only lifecycle transitions.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION close_definitions_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'close_definitions row_version must advance by one';
    END IF;
    IF NEW.entity_id <> OLD.entity_id OR NEW.book_id <> OLD.book_id
       OR NEW.code <> OLD.code THEN
        RAISE EXCEPTION 'close_definitions natural key is immutable';
    END IF;
    IF NEW.version < OLD.version THEN
        RAISE EXCEPTION 'close_definitions version never moves backward';
    END IF;
    IF NOT (
        (OLD.status = 'DRAFT' AND NEW.status IN ('DRAFT', 'ACTIVE', 'RETIRED'))
        OR (OLD.status = 'ACTIVE' AND NEW.status IN ('ACTIVE', 'RETIRED'))
        OR (OLD.status = 'RETIRED' AND NEW.status = 'RETIRED')
    ) THEN
        RAISE EXCEPTION 'illegal close_definition transition % -> %',
            OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS close_definitions_guard ON close_definitions;
CREATE TRIGGER close_definitions_guard
    BEFORE UPDATE ON close_definitions
    FOR EACH ROW EXECUTE FUNCTION close_definitions_guard();

DROP TRIGGER IF EXISTS close_definitions_no_delete ON close_definitions;
CREATE TRIGGER close_definitions_no_delete
    BEFORE DELETE ON close_definitions
    FOR EACH ROW EXECUTE FUNCTION close_append_only();

CREATE OR REPLACE FUNCTION close_runs_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'close_runs row_version must advance by one';
    END IF;
    IF NEW.entity_id <> OLD.entity_id OR NEW.book_id <> OLD.book_id
       OR NEW.fiscal_period_id <> OLD.fiscal_period_id
       OR NEW.definition_id <> OLD.definition_id
       OR NEW.definition_version <> OLD.definition_version THEN
        RAISE EXCEPTION 'close_runs natural key is immutable';
    END IF;
    -- Forward-only lifecycle: OPEN -> COMMITTED -> REOPENED; terminal
    -- states never reopen. OPEN may not "stay" mutated except via the
    -- commit/reopen stamps the guard allows below.
    IF NOT (
        (OLD.status = 'OPEN' AND NEW.status IN ('OPEN', 'COMMITTED'))
        OR (OLD.status = 'COMMITTED' AND NEW.status IN ('COMMITTED', 'REOPENED'))
        OR (OLD.status = 'REOPENED' AND NEW.status = 'REOPENED')
    ) THEN
        RAISE EXCEPTION 'illegal close_run transition % -> %', OLD.status, NEW.status;
    END IF;
    -- Write-once stamps: set once, never overwritten.
    IF OLD.commit_snapshot_id IS NOT NULL
       AND NEW.commit_snapshot_id IS DISTINCT FROM OLD.commit_snapshot_id THEN
        RAISE EXCEPTION 'commit_snapshot_id is write-once';
    END IF;
    IF OLD.committed_command_id IS NOT NULL
       AND NEW.committed_command_id IS DISTINCT FROM OLD.committed_command_id THEN
        RAISE EXCEPTION 'committed_command_id is write-once';
    END IF;
    IF OLD.reopened_command_id IS NOT NULL
       AND NEW.reopened_command_id IS DISTINCT FROM OLD.reopened_command_id THEN
        RAISE EXCEPTION 'reopened_command_id is write-once';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS close_runs_guard ON close_runs;
CREATE TRIGGER close_runs_guard
    BEFORE UPDATE ON close_runs
    FOR EACH ROW EXECUTE FUNCTION close_runs_guard();

DROP TRIGGER IF EXISTS close_runs_no_delete ON close_runs;
CREATE TRIGGER close_runs_no_delete
    BEFORE DELETE ON close_runs
    FOR EACH ROW EXECUTE FUNCTION close_append_only();

CREATE OR REPLACE FUNCTION close_period_epochs_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'close_period_epochs row_version must advance by one';
    END IF;
    IF NEW.close_epoch < OLD.close_epoch OR NEW.reopen_epoch < OLD.reopen_epoch THEN
        RAISE EXCEPTION 'epoch watermarks never move backward';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS close_period_epochs_guard ON close_period_epochs;
CREATE TRIGGER close_period_epochs_guard
    BEFORE UPDATE ON close_period_epochs
    FOR EACH ROW EXECUTE FUNCTION close_period_epochs_guard();

DROP TRIGGER IF EXISTS close_period_epochs_no_delete ON close_period_epochs;
CREATE TRIGGER close_period_epochs_no_delete
    BEFORE DELETE ON close_period_epochs
    FOR EACH ROW EXECUTE FUNCTION close_append_only();
