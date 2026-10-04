-- X01: deterministic financial controls + observability (tenant schema,
-- idempotent DDL — DO-block enum-free vocabulary, IF NOT EXISTS, no
-- CREATE INDEX CONCURRENTLY).
--
-- Four tables:
--   control_definitions        — the versioned registry row (one per
--                                (entity, control_key)); controls are DATA.
--   control_threshold_policies — effective-dated threshold revisions; the
--                                version + params on every verdict come
--                                from here.
--   control_evaluations        — append-only verdict log; every evaluation
--                                records the cutoff, the policy applied,
--                                the source watermark/lag and the exact
--                                inputs that produced the verdict.
--   control_findings           — one row per (entity, dedupe_key) anomaly;
--                                OPEN → ACKED → RESOLVED is evidence-driven
--                                only (ack ≠ repair; resolution requires a
--                                fresh evaluation that finds the source
--                                clean).
--
-- Guard triggers mirror sibling lanes: row_version CAS + frozen identity
-- on mutable rows; control_evaluations is strictly append-only.

-- ---------------------------------------------------------------------------
-- control_definitions — the versioned control registry. A control is a row,
-- never a hardcoded heuristic: key, name, typed source, severity, owner,
-- queue, enablement, plus a monotonically increasing `version` bumped on
-- every spec change.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS control_definitions (
    control_id      UUID PRIMARY KEY,
    entity_id       UUID NOT NULL,
    -- Identifier key — one of the §15.1 names ('connector-freshness', …)
    -- or a tenant-defined key bound to a typed source_kind.
    control_key     VARCHAR(64) NOT NULL,
    name            VARCHAR(128) NOT NULL,
    -- The typed source query this control evaluates (fixed vocabulary —
    -- arbitrary SQL is never registered).
    source_kind     VARCHAR(32) NOT NULL
                    CHECK (source_kind IN (
                      'CONNECTOR_FRESHNESS','UNMATCHED_RESIDUAL','OVERDUE_WORK',
                      'MISSING_EVIDENCE','DUPLICATE_RISK','FAILED_EXECUTION',
                      'PERIOD_BLOCKER','PROJECTION_PARITY')),
    severity        VARCHAR(8) NOT NULL
                    CHECK (severity IN ('INFO','WARN','CRITICAL')),
    -- The owning team/role surfaced on alerts (display + routing only).
    owner           VARCHAR(128) NOT NULL,
    -- The WorkItem queue findings materialize onto (default 'controls').
    queue           VARCHAR(64) NOT NULL DEFAULT 'controls',
    enabled         BOOLEAN NOT NULL DEFAULT TRUE,
    -- Required alerts cannot be dismissed on the WorkItem surface (§8.3).
    required        BOOLEAN NOT NULL DEFAULT TRUE,
    description     TEXT NOT NULL DEFAULT '',
    -- Monotonic definition version — +1 whenever a register call changes
    -- any definition field or appends a policy revision. The version on
    -- every verdict is what "versioned control" means.
    version         INTEGER NOT NULL DEFAULT 1 CHECK (version > 0),
    created_command_id UUID NOT NULL,
    created_by      VARCHAR(128) NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version     BIGINT NOT NULL DEFAULT 1 CHECK (row_version > 0),
    UNIQUE (entity_id, control_key)
);

-- ---------------------------------------------------------------------------
-- control_threshold_policies — effective-dated threshold revisions. The
-- applicable row at evaluation cutoff T is the latest revision with
-- effective_from <= T::date AND (effective_to IS NULL OR effective_to >
-- T::date). Registering a revision closes the previously open-ended one.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS control_threshold_policies (
    policy_id       UUID PRIMARY KEY,
    control_id      UUID NOT NULL REFERENCES control_definitions (control_id),
    entity_id       UUID NOT NULL,
    revision        INTEGER NOT NULL CHECK (revision > 0),
    effective_from  DATE NOT NULL,
    effective_to    DATE,
    params          JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_command_id UUID NOT NULL,
    created_by      VARCHAR(128) NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (control_id, revision),
    UNIQUE (control_id, effective_from),
    CHECK (effective_to IS NULL OR effective_to > effective_from)
);
CREATE INDEX IF NOT EXISTS control_policies_window
    ON control_threshold_policies (control_id, effective_from);

-- ---------------------------------------------------------------------------
-- control_evaluations — append-only verdict log. One row per control per
-- evaluation run; the "threshold policies explain results" surface.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS control_evaluations (
    evaluation_id   UUID PRIMARY KEY,
    entity_id       UUID NOT NULL,
    control_id      UUID NOT NULL REFERENCES control_definitions (control_id),
    -- NULL when no policy applied at the cutoff (verdict UNAVAILABLE).
    policy_id       UUID REFERENCES control_threshold_policies (policy_id),
    policy_revision INTEGER,
    control_version INTEGER NOT NULL,
    -- Denormalized key — the read surface filters/orders without a join.
    control_key     VARCHAR(64) NOT NULL,
    evaluated_at    TIMESTAMPTZ NOT NULL,
    verdict         VARCHAR(16) NOT NULL
                    CHECK (verdict IN ('CLEAN','FIRING','UNAVAILABLE')),
    -- 'source_missing' | 'source_stale' | 'no_policy' on UNAVAILABLE.
    reason_code     VARCHAR(64),
    -- Freshness metadata (§20 observability): the newest activity observed
    -- in the source and its lag behind the cutoff.
    source_watermark TIMESTAMPTZ,
    source_lag_secs BIGINT,
    subject_count   INTEGER NOT NULL DEFAULT 0,
    open_findings   INTEGER NOT NULL DEFAULT 0,
    resolved_findings INTEGER NOT NULL DEFAULT 0,
    -- The inputs that produced the verdict: params + observed subjects +
    -- resolved dedupe keys (explanation, not raw payload).
    inputs          JSONB NOT NULL DEFAULT '{}'::jsonb,
    command_id      UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS control_evaluations_control
    ON control_evaluations (control_id, evaluated_at DESC);
CREATE INDEX IF NOT EXISTS control_evaluations_entity
    ON control_evaluations (entity_id, evaluated_at DESC);

-- ---------------------------------------------------------------------------
-- control_findings — one row per unresolved anomaly signature. The dedupe
-- key is what re-firing never duplicates; work_item_id links the P10 alert.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS control_findings (
    finding_id      UUID PRIMARY KEY,
    entity_id       UUID NOT NULL,
    control_id      UUID NOT NULL REFERENCES control_definitions (control_id),
    dedupe_key      VARCHAR(255) NOT NULL,
    -- The domain source the anomaly lives on (work item source_kind/id).
    subject_kind    VARCHAR(64) NOT NULL,
    subject_id      VARCHAR(128) NOT NULL,
    state           VARCHAR(8) NOT NULL DEFAULT 'OPEN'
                    CHECK (state IN ('OPEN','ACKED','RESOLVED')),
    -- Bumped on every reopen/material change — drives the WorkItem
    -- version-bump reopen in workitem::create.
    finding_version BIGINT NOT NULL DEFAULT 1 CHECK (finding_version > 0),
    -- The per-subject metric that explains WHY it fired (observed vs
    -- threshold), refreshed every firing evaluation.
    metric          JSONB NOT NULL DEFAULT '{}'::jsonb,
    work_item_id    UUID,
    first_evaluation_id UUID NOT NULL,
    last_evaluation_id  UUID NOT NULL,
    opened_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    acked_by        VARCHAR(128),
    acked_at        TIMESTAMPTZ,
    ack_note        VARCHAR(512),
    -- Write-once per resolution; cleared when the anomaly recurs.
    resolved_at     TIMESTAMPTZ,
    resolved_evaluation_id UUID,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version     BIGINT NOT NULL DEFAULT 1 CHECK (row_version > 0),
    UNIQUE (entity_id, dedupe_key)
);
CREATE INDEX IF NOT EXISTS control_findings_state
    ON control_findings (entity_id, state);
CREATE INDEX IF NOT EXISTS control_findings_control
    ON control_findings (control_id, state);
CREATE INDEX IF NOT EXISTS control_findings_subject
    ON control_findings (subject_kind, subject_id);

-- ---------------------------------------------------------------------------
-- Row guards: frozen identity + row_version CAS on the mutable tables,
-- strict append-only on the evaluation log.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION control_definitions_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.control_id      IS DISTINCT FROM OLD.control_id
       OR NEW.entity_id    IS DISTINCT FROM OLD.entity_id
       OR NEW.control_key  IS DISTINCT FROM OLD.control_key
       OR NEW.source_kind  IS DISTINCT FROM OLD.source_kind
       OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
       OR NEW.created_by   IS DISTINCT FROM OLD.created_by
       OR NEW.created_at   IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field_violation:control_definitions';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:control_definitions';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS control_definitions_guard ON control_definitions;
CREATE TRIGGER control_definitions_guard BEFORE UPDATE ON control_definitions
    FOR EACH ROW EXECUTE FUNCTION control_definitions_guard();

CREATE OR REPLACE FUNCTION control_policies_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.policy_id       IS DISTINCT FROM OLD.policy_id
       OR NEW.control_id   IS DISTINCT FROM OLD.control_id
       OR NEW.entity_id    IS DISTINCT FROM OLD.entity_id
       OR NEW.revision     IS DISTINCT FROM OLD.revision
       OR NEW.effective_from IS DISTINCT FROM OLD.effective_from
       OR NEW.params       IS DISTINCT FROM OLD.params
       OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
       OR NEW.created_by   IS DISTINCT FROM OLD.created_by
       OR NEW.created_at   IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field_violation:control_threshold_policies';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION control_policies_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:control_threshold_policies';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS control_policies_guard ON control_threshold_policies;
CREATE TRIGGER control_policies_guard BEFORE UPDATE ON control_threshold_policies
    FOR EACH ROW EXECUTE FUNCTION control_policies_guard();
DROP TRIGGER IF EXISTS control_policies_no_delete ON control_threshold_policies;
CREATE TRIGGER control_policies_no_delete BEFORE DELETE ON control_threshold_policies
    FOR EACH ROW EXECUTE FUNCTION control_policies_append_only();

CREATE OR REPLACE FUNCTION control_evaluations_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:control_evaluations';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS control_evaluations_no_update ON control_evaluations;
CREATE TRIGGER control_evaluations_no_update BEFORE UPDATE ON control_evaluations
    FOR EACH ROW EXECUTE FUNCTION control_evaluations_append_only();
DROP TRIGGER IF EXISTS control_evaluations_no_delete ON control_evaluations;
CREATE TRIGGER control_evaluations_no_delete BEFORE DELETE ON control_evaluations
    FOR EACH ROW EXECUTE FUNCTION control_evaluations_append_only();

CREATE OR REPLACE FUNCTION control_findings_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.finding_id       IS DISTINCT FROM OLD.finding_id
       OR NEW.entity_id     IS DISTINCT FROM OLD.entity_id
       OR NEW.control_id    IS DISTINCT FROM OLD.control_id
       OR NEW.dedupe_key    IS DISTINCT FROM OLD.dedupe_key
       OR NEW.subject_kind  IS DISTINCT FROM OLD.subject_kind
       OR NEW.subject_id    IS DISTINCT FROM OLD.subject_id
       OR NEW.first_evaluation_id IS DISTINCT FROM OLD.first_evaluation_id
       OR NEW.opened_at     IS DISTINCT FROM OLD.opened_at
       OR NEW.created_at    IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field_violation:control_findings';
    END IF;
    -- Resolution is write-once per episode: once resolved_at is set the
    -- row may reopen (state back to OPEN, resolved_at cleared together)
    -- but a resolved timestamp may never be rewritten.
    IF OLD.resolved_at IS NOT NULL
       AND NEW.resolved_at IS DISTINCT FROM OLD.resolved_at
       AND NEW.resolved_at IS NOT NULL THEN
        RAISE EXCEPTION 'frozen_field_violation:control_findings.resolved_at';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:control_findings';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS control_findings_guard ON control_findings;
CREATE TRIGGER control_findings_guard BEFORE UPDATE ON control_findings
    FOR EACH ROW EXECUTE FUNCTION control_findings_guard();
