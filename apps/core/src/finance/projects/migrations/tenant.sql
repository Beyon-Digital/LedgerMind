-- O05 — Projects, budgets, recurring schedules and commitments tenant
-- schema (handoff §13.4/§13.5 + §25). Owned tables:
--
--   proj_cost_centers         — cost-center master; each maps into the
--                               P04 COST_CENTER dimension.
--   proj_projects             — the project/job aggregate; maps into the
--   proj_project_events         P04 PROJECT dimension via dimension sets.
--   proj_budgets              — the project budget authority. Disjoint
--                               stages (reserved → committed → accrued →
--                               invoiced → paid); `released` is a
--                               disposal counter, `remaining` derived.
--   proj_budget_events        — append-only stage journal, deduped.
--   proj_commitments          — project spend commitments; approval draws
--   proj_commitment_events      available → COMMITTED under FOR UPDATE.
--   proj_time_entries         — operational time records. The priced_*
--                               columns are write-once and NULL until
--                               PRICED: unpriced time carries no money.
--   proj_cost_entries         — non-time cost facts (already money).
--   proj_rate_profiles        — billable-rate profiles.
--   proj_rate_versions        — effective-dated, approval-gated versions.
--   proj_rate_version_lines   — rate_key → unit_price per version.
--   proj_milestones           — project milestones.
--   proj_recur_templates      — recurring schedule headers; a template
--   proj_recur_template_versions  never posts — it emits drafts/intents.
--   proj_recur_occurrences    — one row per stable occurrence key
--                               (UNIQUE — the dedupe anchor); state
--                               carries missed/failed visibility.
--   proj_recur_usage          — metered usage aggregated per period.
--   proj_recur_events         — template lifecycle journal.
--   proj_wip_policies         — gated WIP policy definitions.
--   proj_wip_evaluations      — labeled WIP computations/recognitions
--                               (never ledger postings).
--   proj_allocation_drivers   — bounded FIXED_WEIGHTS drivers.
--   proj_allocations          — exact distribution runs + lines.
--   proj_allocation_lines
--
-- Conventions mirror finance/procurement: VARCHAR+CHECK vocab, idempotent
-- statements, append-only event journals, BEFORE UPDATE guard triggers
-- (write-once origin facts, transition matrices, forward-only
-- row_version). No CREATE INDEX CONCURRENTLY.

-- ---------------------------------------------------------------------
-- proj_cost_centers — cost-center master
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_cost_centers (
    cost_center_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    code VARCHAR(64) NOT NULL,
    name VARCHAR(255) NOT NULL,
    manager_id UUID,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'ACTIVE',
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code),
    CHECK (lifecycle IN ('ACTIVE','INACTIVE')),
    CHECK (code = btrim(code) AND length(code) > 0),
    CHECK (row_version > 0)
);

-- ---------------------------------------------------------------------
-- proj_projects — the project/job aggregate
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_projects (
    project_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID,
    code VARCHAR(64) NOT NULL,
    name VARCHAR(255) NOT NULL,
    customer_party_id UUID REFERENCES parties (party_id),
    cost_center_id UUID REFERENCES proj_cost_centers (cost_center_id),
    -- P04 dimension mapping: the set carrying PROJECT:<code> (+
    -- COST_CENTER:<cc> when present).
    dimension_set_id UUID REFERENCES dimension_sets (id),
    default_rate_profile_id UUID,
    currency VARCHAR(3) NOT NULL,
    start_date DATE,
    end_date DATE,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'DRAFT',
    -- RESTRICTED elevates detail reads to audit-read principals only.
    privacy VARCHAR(10) NOT NULL DEFAULT 'STANDARD',
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code),
    CHECK (lifecycle IN ('DRAFT','ACTIVE','ON_HOLD','CLOSED','CANCELLED')),
    CHECK (privacy IN ('STANDARD','RESTRICTED')),
    CHECK (code = btrim(code) AND length(code) > 0),
    CHECK (start_date IS NULL OR end_date IS NULL OR end_date >= start_date),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_projects_entity
    ON proj_projects (entity_id, lifecycle);
CREATE INDEX IF NOT EXISTS idx_proj_projects_customer
    ON proj_projects (entity_id, customer_party_id)
    WHERE customer_party_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS proj_project_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    project_id UUID NOT NULL REFERENCES proj_projects (project_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (project_id, seq),
    CHECK (kind IN ('CREATED','ACTIVATED','HELD','RESUMED','CLOSED',
                    'CANCELLED','UPDATED')),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- proj_budgets — the project's single budget authority (same disjoint
-- stage discipline as the procurement authority)
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_budgets (
    budget_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    project_id UUID NOT NULL REFERENCES proj_projects (project_id),
    name VARCHAR(127) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    enforcement VARCHAR(10) NOT NULL,
    period_start DATE NOT NULL,
    period_end DATE NOT NULL,
    limit_amount NUMERIC(28,4) NOT NULL,
    reserved NUMERIC(28,4) NOT NULL DEFAULT 0,
    committed NUMERIC(28,4) NOT NULL DEFAULT 0,
    accrued NUMERIC(28,4) NOT NULL DEFAULT 0,
    invoiced NUMERIC(28,4) NOT NULL DEFAULT 0,
    paid NUMERIC(28,4) NOT NULL DEFAULT 0,
    released NUMERIC(28,4) NOT NULL DEFAULT 0,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'ACTIVE',
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, project_id, name),
    CHECK (enforcement IN ('HARD','SOFT','ADVISORY')),
    CHECK (lifecycle IN ('ACTIVE','CLOSED')),
    CHECK (period_end > period_start),
    CHECK (limit_amount >= 0),
    CHECK (reserved >= 0 AND committed >= 0 AND accrued >= 0
           AND invoiced >= 0 AND paid >= 0 AND released >= 0),
    -- HARD budgets can never overspend; SOFT/ADVISORY show negative
    -- headroom honestly.
    CHECK (enforcement <> 'HARD'
           OR limit_amount - (reserved + committed + accrued + invoiced + paid) >= 0),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_budgets_project
    ON proj_budgets (project_id, lifecycle);

CREATE TABLE IF NOT EXISTS proj_budget_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    budget_id UUID NOT NULL REFERENCES proj_budgets (budget_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(10) NOT NULL,
    from_stage VARCHAR(10),
    to_stage VARCHAR(10) NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    -- 'COMMITMENT' | 'TIME_ENTRY' | 'COST_ENTRY' | 'INVOICE_REF' |
    -- 'SETTLEMENT_REF' | 'BUDGET_ADMIN' | 'MILESTONE'
    source_kind VARCHAR(16) NOT NULL,
    source_id VARCHAR(64) NOT NULL,
    dedupe_key VARCHAR(255) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, budget_id, seq),
    UNIQUE (entity_id, budget_id, dedupe_key),
    CHECK (kind IN ('RESERVE','COMMIT','RELEASE','ACCRUE','UNACCRUE',
                    'INVOICE','PAY')),
    CHECK (from_stage IS NULL OR from_stage IN ('RESERVED','COMMITTED',
                                                'ACCRUED','INVOICED','PAID')),
    CHECK (to_stage IN ('RESERVED','COMMITTED','ACCRUED','INVOICED',
                        'PAID','RELEASED')),
    CHECK (amount > 0),
    CHECK (seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_budget_events_source
    ON proj_budget_events (entity_id, source_kind, source_id);

-- ---------------------------------------------------------------------
-- proj_commitments — spend commitments against a project budget
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_commitments (
    commitment_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    project_id UUID NOT NULL REFERENCES proj_projects (project_id),
    budget_id UUID REFERENCES proj_budgets (budget_id),
    party_id UUID REFERENCES parties (party_id),
    description VARCHAR(512) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    -- Mirror of the COMMITTED-stage draw for this commitment.
    committed_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    -- Amount moved COMMITTED → ACCRUED (consumed).
    consumed_amount NUMERIC(28,4) NOT NULL DEFAULT 0,
    lifecycle VARCHAR(20) NOT NULL DEFAULT 'DRAFT',
    approval_id UUID,
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    CHECK (lifecycle IN ('DRAFT','SUBMITTED','COMMITTED',
                         'PARTIALLY_CONSUMED','CONSUMED','RELEASED',
                         'CANCELLED')),
    CHECK (amount > 0),
    -- committed_amount = live COMMITTED hold (consume/release drain it);
    -- consumed_amount = cumulative accrued; released value is implicit.
    CHECK (committed_amount >= 0),
    CHECK (consumed_amount >= 0),
    CHECK (committed_amount + consumed_amount <= amount),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_commitments_project
    ON proj_commitments (project_id, lifecycle);
CREATE UNIQUE INDEX IF NOT EXISTS idx_proj_commitments_approval
    ON proj_commitments (approval_id) WHERE approval_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS proj_commitment_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    commitment_id UUID NOT NULL REFERENCES proj_commitments (commitment_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(20) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (commitment_id, seq),
    CHECK (kind IN ('CREATED','SUBMITTED','COMMITTED','CONSUMED',
                    'RELEASED','CANCELLED','BUDGET_DENIED',
                    'COMMIT_RETRIED')),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- proj_time_entries — operational time records (money only once priced
-- under an approved rate version)
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_time_entries (
    time_entry_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    project_id UUID NOT NULL REFERENCES proj_projects (project_id),
    cost_center_id UUID REFERENCES proj_cost_centers (cost_center_id),
    worker_principal_id UUID NOT NULL,
    worker_kind VARCHAR(16) NOT NULL,
    rate_key VARCHAR(64) NOT NULL,
    work_date DATE NOT NULL,
    hours NUMERIC(28,8) NOT NULL,
    classification VARCHAR(12) NOT NULL,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'DRAFT',
    -- Priced fields: write-once, all-or-nothing, NULL until PRICED.
    rate_profile_id UUID,
    rate_version_no INTEGER,
    unit_price NUMERIC(28,8),
    priced_amount NUMERIC(28,4),
    priced_at TIMESTAMPTZ,
    priced_command_id UUID,
    billed_state VARCHAR(8) NOT NULL DEFAULT 'UNBILLED',
    billed_ref VARCHAR(127),
    billed_command_id UUID,
    memo VARCHAR(512),
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    CHECK (worker_kind IN ('USER','SERVICE_PRINCIPAL')),
    CHECK (classification IN ('BILLABLE','NON_BILLABLE')),
    CHECK (lifecycle IN ('DRAFT','APPROVED','PRICED','REJECTED',
                         'CANCELLED')),
    CHECK (billed_state IN ('UNBILLED','BILLED')),
    CHECK (hours > 0),
    CHECK (billed_state <> 'BILLED' OR lifecycle = 'PRICED'),
    -- The money-null invariant: unpriced time carries no priced fields.
    CHECK (lifecycle = 'PRICED' OR (rate_profile_id IS NULL
           AND rate_version_no IS NULL AND unit_price IS NULL
           AND priced_amount IS NULL AND priced_at IS NULL
           AND priced_command_id IS NULL)),
    CHECK (lifecycle <> 'PRICED' OR (rate_profile_id IS NOT NULL
           AND rate_version_no IS NOT NULL AND unit_price IS NOT NULL
           AND priced_amount IS NOT NULL AND priced_at IS NOT NULL
           AND priced_command_id IS NOT NULL)),
    CHECK (rate_version_no IS NULL OR rate_version_no > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_time_entries_project
    ON proj_time_entries (project_id, lifecycle, work_date);
CREATE INDEX IF NOT EXISTS idx_proj_time_entries_worker
    ON proj_time_entries (project_id, worker_principal_id);

-- ---------------------------------------------------------------------
-- proj_cost_entries — non-time cost facts (these are already money:
-- supplier-side amounts recorded at cost)
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_cost_entries (
    cost_entry_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    project_id UUID NOT NULL REFERENCES proj_projects (project_id),
    cost_center_id UUID REFERENCES proj_cost_centers (cost_center_id),
    supplier_party_id UUID REFERENCES parties (party_id),
    entry_date DATE NOT NULL,
    description VARCHAR(512) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    classification VARCHAR(12) NOT NULL,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'RECORDED',
    billed_state VARCHAR(8) NOT NULL DEFAULT 'UNBILLED',
    billed_ref VARCHAR(127),
    billed_command_id UUID,
    dedupe_key VARCHAR(255) NOT NULL,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, project_id, dedupe_key),
    CHECK (classification IN ('BILLABLE','NON_BILLABLE')),
    CHECK (lifecycle IN ('RECORDED','APPROVED','CANCELLED')),
    CHECK (billed_state IN ('UNBILLED','BILLED')),
    CHECK (billed_state <> 'BILLED' OR lifecycle = 'APPROVED'),
    CHECK (amount >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_cost_entries_project
    ON proj_cost_entries (project_id, lifecycle, entry_date);

-- ---------------------------------------------------------------------
-- proj_rate_profiles + versions — effective-dated pricing
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_rate_profiles (
    rate_profile_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    name VARCHAR(127) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'ACTIVE',
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, name),
    CHECK (lifecycle IN ('ACTIVE','RETIRED')),
    CHECK (row_version > 0)
);

CREATE TABLE IF NOT EXISTS proj_rate_versions (
    rate_version_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    rate_profile_id UUID NOT NULL REFERENCES proj_rate_profiles (rate_profile_id),
    version_no INTEGER NOT NULL,
    effective_from DATE NOT NULL,
    effective_to DATE,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'DRAFT',
    approved_command_id UUID,
    approved_by_id UUID,
    approved_at TIMESTAMPTZ,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (rate_profile_id, version_no),
    UNIQUE (rate_profile_id, effective_from),
    CHECK (lifecycle IN ('DRAFT','APPROVED','RETIRED')),
    CHECK (effective_to IS NULL OR effective_to > effective_from),
    CHECK (version_no > 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_rate_versions_profile
    ON proj_rate_versions (rate_profile_id, lifecycle, effective_from);

CREATE TABLE IF NOT EXISTS proj_rate_version_lines (
    rate_line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    rate_version_id UUID NOT NULL REFERENCES proj_rate_versions (rate_version_id),
    rate_key VARCHAR(64) NOT NULL,
    unit_price NUMERIC(28,8) NOT NULL,
    UNIQUE (rate_version_id, rate_key),
    CHECK (unit_price >= 0)
);

ALTER TABLE proj_projects
    DROP CONSTRAINT IF EXISTS proj_projects_rate_profile_fk;
ALTER TABLE proj_projects
    ADD CONSTRAINT proj_projects_rate_profile_fk
    FOREIGN KEY (default_rate_profile_id)
    REFERENCES proj_rate_profiles (rate_profile_id);

ALTER TABLE proj_time_entries
    DROP CONSTRAINT IF EXISTS proj_time_entries_rate_profile_fk;
ALTER TABLE proj_time_entries
    ADD CONSTRAINT proj_time_entries_rate_profile_fk
    FOREIGN KEY (rate_profile_id)
    REFERENCES proj_rate_profiles (rate_profile_id);

-- ---------------------------------------------------------------------
-- proj_milestones
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_milestones (
    milestone_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    project_id UUID NOT NULL REFERENCES proj_projects (project_id),
    seq INTEGER NOT NULL,
    name VARCHAR(255) NOT NULL,
    due_date DATE,
    amount NUMERIC(28,4),
    currency VARCHAR(3),
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'PENDING',
    reached_command_id UUID,
    reached_at TIMESTAMPTZ,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (project_id, seq),
    CHECK (lifecycle IN ('PENDING','REACHED','CANCELLED')),
    CHECK (amount IS NULL OR amount >= 0),
    CHECK (seq > 0),
    CHECK (row_version > 0)
);

-- ---------------------------------------------------------------------
-- proj_recur_templates + versions — the recurring schedule. A template
-- never posts: each period emits a draft (or a bound approval intent)
-- keyed by a stable occurrence key.
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_recur_templates (
    template_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID NOT NULL,
    project_id UUID REFERENCES proj_projects (project_id),
    party_id UUID NOT NULL REFERENCES parties (party_id),
    code VARCHAR(64) NOT NULL,
    document_kind VARCHAR(8) NOT NULL,
    generation_mode VARCHAR(16) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    frequency VARCHAR(10) NOT NULL,
    start_date DATE NOT NULL,
    end_date DATE,
    -- Occurrences per term; NULL = open-ended.
    cycles_total INTEGER,
    renewal VARCHAR(8) NOT NULL DEFAULT 'NONE',
    -- AUTO/MANUAL: cycles granted per renewal event.
    renewal_cycles INTEGER,
    -- AUTO: maximum renewal events (NULL = unbounded).
    max_renewals INTEGER,
    renewals_used INTEGER NOT NULL DEFAULT 0,
    -- Cancellation effective-time: NULL | IMMEDIATE | PERIOD_END.
    cancel_effective VARCHAR(10),
    cancelled_command_id UUID,
    cancelled_at TIMESTAMPTZ,
    -- Cursor: the next period start not yet materialized.
    next_period_start DATE NOT NULL,
    -- Count of occurrences GENERATED so far (informational — the term
    -- boundary compares materialized occurrence_index instead).
    generated_count INTEGER NOT NULL DEFAULT 0,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'ACTIVE',
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code),
    CHECK (document_kind IN ('INVOICE','BILL')),
    CHECK (generation_mode IN ('DRAFT','APPROVAL_INTENT')),
    CHECK (frequency IN ('MONTHLY','QUARTERLY','ANNUAL')),
    CHECK (renewal IN ('NONE','AUTO','MANUAL')),
    CHECK (cancel_effective IS NULL
           OR cancel_effective IN ('IMMEDIATE','PERIOD_END')),
    CHECK (lifecycle IN ('ACTIVE','SUSPENDED','COMPLETED','CANCELLED')),
    CHECK (code = btrim(code) AND length(code) > 0),
    CHECK (cycles_total IS NULL OR cycles_total > 0),
    CHECK (renewal_cycles IS NULL OR renewal_cycles > 0),
    CHECK (max_renewals IS NULL OR max_renewals >= 0),
    CHECK (renewals_used >= 0),
    CHECK (generated_count >= 0),
    CHECK (renewal <> 'NONE' OR renewal_cycles IS NULL),
    CHECK (renewal = 'NONE' OR renewal_cycles IS NOT NULL),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_recur_templates_entity
    ON proj_recur_templates (entity_id, lifecycle, next_period_start);

CREATE TABLE IF NOT EXISTS proj_recur_template_versions (
    template_version_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    template_id UUID NOT NULL REFERENCES proj_recur_templates (template_id),
    version_no INTEGER NOT NULL,
    -- Prospective-only: this version prices occurrences whose
    -- period_start is on/after effective_from.
    effective_from DATE NOT NULL,
    spec JSONB NOT NULL,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (template_id, version_no),
    UNIQUE (template_id, effective_from),
    CHECK (version_no > 0),
    CHECK (row_version > 0)
);

CREATE TABLE IF NOT EXISTS proj_recur_occurrences (
    occurrence_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    template_id UUID NOT NULL REFERENCES proj_recur_templates (template_id),
    -- Stable occurrence key = period start (YYYY-MM-DD) — the dedupe
    -- anchor that makes retried generation impossible to duplicate.
    occurrence_key VARCHAR(10) NOT NULL,
    period_start DATE NOT NULL,
    period_end DATE NOT NULL,
    -- 0-based index across the template's whole schedule.
    occurrence_index INTEGER NOT NULL,
    template_version_no INTEGER,
    state VARCHAR(10) NOT NULL DEFAULT 'PENDING',
    draft_header_id UUID,
    approval_id UUID,
    expected_amount NUMERIC(28,4),
    currency VARCHAR(3),
    job_id UUID,
    failure_reason VARCHAR(255),
    generated_command_id UUID,
    generated_at TIMESTAMPTZ,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, template_id, occurrence_key),
    UNIQUE (template_id, occurrence_index),
    CHECK (state IN ('PENDING','GENERATED','SKIPPED','FAILED')),
    CHECK (period_end > period_start),
    CHECK (occurrence_index >= 0),
    CHECK (state <> 'GENERATED'
           OR ((draft_header_id IS NOT NULL OR approval_id IS NOT NULL)
               AND template_version_no IS NOT NULL
               AND expected_amount IS NOT NULL
               AND generated_command_id IS NOT NULL)),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_recur_occurrences_due
    ON proj_recur_occurrences (entity_id, template_id, state, period_start);
CREATE INDEX IF NOT EXISTS idx_proj_recur_occurrences_draft
    ON proj_recur_occurrences (draft_header_id)
    WHERE draft_header_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS proj_recur_usage (
    usage_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    template_id UUID NOT NULL REFERENCES proj_recur_templates (template_id),
    period_key VARCHAR(10) NOT NULL,
    usage_key VARCHAR(64) NOT NULL,
    quantity NUMERIC(28,8) NOT NULL,
    uom_code VARCHAR(32),
    memo VARCHAR(255),
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, template_id, period_key, usage_key),
    CHECK (quantity >= 0),
    CHECK (length(usage_key) > 0)
);
CREATE INDEX IF NOT EXISTS idx_proj_recur_usage_period
    ON proj_recur_usage (entity_id, template_id, period_key);

CREATE TABLE IF NOT EXISTS proj_recur_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    template_id UUID NOT NULL REFERENCES proj_recur_templates (template_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(24) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (template_id, seq),
    CHECK (kind IN ('CREATED','VERSION_ADDED','ACTIVATED','SUSPENDED',
                    'RESUMED','CANCELLED','COMPLETED','RENEWED',
                    'OCCURRENCE_MATERIALIZED','OCCURRENCE_GENERATED',
                    'OCCURRENCE_FAILED','OCCURRENCE_REPAIRED',
                    'RENEWAL_BLOCKED')),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- proj_wip_policies + evaluations — gated specialist WIP functions;
-- evaluations are labeled computations, never ledger postings and never
-- "billable = revenue".
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_wip_policies (
    policy_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    code VARCHAR(64) NOT NULL,
    name VARCHAR(255) NOT NULL,
    version_no INTEGER NOT NULL,
    method VARCHAR(12) NOT NULL,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'ACTIVE',
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code, version_no),
    CHECK (method IN ('AT_COST')),
    CHECK (lifecycle IN ('ACTIVE','RETIRED')),
    CHECK (version_no > 0),
    CHECK (row_version > 0)
);

CREATE TABLE IF NOT EXISTS proj_wip_evaluations (
    evaluation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    policy_id UUID NOT NULL REFERENCES proj_wip_policies (policy_id),
    policy_version_no INTEGER NOT NULL,
    project_id UUID NOT NULL REFERENCES proj_projects (project_id),
    kind VARCHAR(12) NOT NULL,
    as_of DATE NOT NULL,
    currency VARCHAR(3) NOT NULL,
    cost_total NUMERIC(28,4) NOT NULL,
    billed_total NUMERIC(28,4) NOT NULL,
    wip_amount NUMERIC(28,4) NOT NULL,
    recognizes_evaluation_id UUID
        REFERENCES proj_wip_evaluations (evaluation_id),
    approval_id UUID,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, project_id, kind, as_of),
    CHECK (kind IN ('EVALUATION','RECOGNITION')),
    CHECK (wip_amount >= 0),
    CHECK (kind <> 'RECOGNITION'
           OR (recognizes_evaluation_id IS NOT NULL
               AND approval_id IS NOT NULL))
);

-- ---------------------------------------------------------------------
-- proj_allocation_drivers + runs — bounded FIXED_WEIGHTS distribution
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS proj_allocation_drivers (
    driver_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    code VARCHAR(64) NOT NULL,
    name VARCHAR(255) NOT NULL,
    kind VARCHAR(16) NOT NULL,
    -- {"targets":[{"project_id":uuid, "weight":"0.5"}, ...]} —
    -- weights sum to exactly 1.
    spec JSONB NOT NULL,
    lifecycle VARCHAR(10) NOT NULL DEFAULT 'ACTIVE',
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code),
    CHECK (kind IN ('FIXED_WEIGHTS')),
    CHECK (lifecycle IN ('ACTIVE','RETIRED')),
    CHECK (row_version > 0)
);

CREATE TABLE IF NOT EXISTS proj_allocations (
    allocation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    driver_id UUID NOT NULL REFERENCES proj_allocation_drivers (driver_id),
    driver_version BIGINT NOT NULL,
    pool_amount NUMERIC(28,4) NOT NULL,
    currency VARCHAR(3) NOT NULL,
    source_ref VARCHAR(127) NOT NULL,
    as_of DATE NOT NULL,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- One run per (driver, source ref) — reruns dedupe.
    UNIQUE (entity_id, driver_id, source_ref),
    CHECK (pool_amount >= 0),
    CHECK (driver_version > 0)
);

CREATE TABLE IF NOT EXISTS proj_allocation_lines (
    allocation_line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    allocation_id UUID NOT NULL REFERENCES proj_allocations (allocation_id),
    seq INTEGER NOT NULL,
    project_id UUID REFERENCES proj_projects (project_id),
    cost_center_id UUID REFERENCES proj_cost_centers (cost_center_id),
    weight NUMERIC(28,8) NOT NULL,
    amount NUMERIC(28,4) NOT NULL,
    UNIQUE (allocation_id, seq),
    CHECK (weight > 0),
    CHECK (amount >= 0),
    CHECK (seq > 0),
    CHECK ((project_id IS NOT NULL)::int + (cost_center_id IS NOT NULL)::int = 1)
);

-- ---------------------------------------------------------------------
-- Guard triggers
-- ---------------------------------------------------------------------

CREATE OR REPLACE FUNCTION proj_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'proj journal tables are append-only';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION proj_project_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proj_projects row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.code <> OLD.code
        OR NEW.book_id IS DISTINCT FROM OLD.book_id
        OR NEW.dimension_set_id IS DISTINCT FROM OLD.dimension_set_id
        OR NEW.currency <> OLD.currency
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proj_projects origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'DRAFT' AND NEW.lifecycle IN ('ACTIVE','CANCELLED'))
            OR (OLD.lifecycle = 'ACTIVE' AND NEW.lifecycle IN ('ON_HOLD','CLOSED','CANCELLED'))
            OR (OLD.lifecycle = 'ON_HOLD' AND NEW.lifecycle IN ('ACTIVE','CLOSED','CANCELLED'))
        ) THEN
            RAISE EXCEPTION 'proj_projects lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'proj_projects event_seq is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proj_projects_guard ON proj_projects;
CREATE TRIGGER proj_projects_guard BEFORE UPDATE ON proj_projects
    FOR EACH ROW EXECUTE FUNCTION proj_project_guard();

CREATE OR REPLACE FUNCTION proj_budget_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proj_budgets row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.project_id <> OLD.project_id
        OR NEW.name <> OLD.name
        OR NEW.currency <> OLD.currency
        OR NEW.enforcement <> OLD.enforcement
        OR NEW.period_start <> OLD.period_start
        OR NEW.period_end <> OLD.period_end
        OR NEW.limit_amount <> OLD.limit_amount
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proj_budgets origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (OLD.lifecycle = 'ACTIVE' AND NEW.lifecycle = 'CLOSED') THEN
            RAISE EXCEPTION 'proj_budgets lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'proj_budgets event_seq is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proj_budgets_guard ON proj_budgets;
CREATE TRIGGER proj_budgets_guard BEFORE UPDATE ON proj_budgets
    FOR EACH ROW EXECUTE FUNCTION proj_budget_guard();

CREATE OR REPLACE FUNCTION proj_commitment_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proj_commitments row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.project_id <> OLD.project_id
        OR NEW.budget_id IS DISTINCT FROM OLD.budget_id
        OR NEW.currency <> OLD.currency
        OR NEW.amount <> OLD.amount
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proj_commitments origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'DRAFT' AND NEW.lifecycle IN ('SUBMITTED','CANCELLED'))
            OR (OLD.lifecycle = 'SUBMITTED' AND NEW.lifecycle IN ('COMMITTED','CANCELLED'))
            OR (OLD.lifecycle = 'COMMITTED' AND NEW.lifecycle IN ('PARTIALLY_CONSUMED','CONSUMED','RELEASED'))
            OR (OLD.lifecycle = 'PARTIALLY_CONSUMED' AND NEW.lifecycle IN ('CONSUMED','RELEASED'))
        ) THEN
            RAISE EXCEPTION 'proj_commitments lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'proj_commitments event_seq is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proj_commitments_guard ON proj_commitments;
CREATE TRIGGER proj_commitments_guard BEFORE UPDATE ON proj_commitments
    FOR EACH ROW EXECUTE FUNCTION proj_commitment_guard();

CREATE OR REPLACE FUNCTION proj_time_entry_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proj_time_entries row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.project_id <> OLD.project_id
        OR NEW.worker_principal_id <> OLD.worker_principal_id
        OR NEW.worker_kind <> OLD.worker_kind
        OR NEW.work_date <> OLD.work_date
        OR NEW.hours <> OLD.hours
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proj_time_entries origin facts are write-once';
    END IF;
    -- Priced facts are write-once: repricing is a correction, never an
    -- in-place rewrite.
    IF OLD.priced_amount IS NOT NULL
        AND (NEW.unit_price <> OLD.unit_price
             OR NEW.priced_amount <> OLD.priced_amount
             OR NEW.rate_version_no IS DISTINCT FROM OLD.rate_version_no
             OR NEW.rate_profile_id IS DISTINCT FROM OLD.rate_profile_id) THEN
        RAISE EXCEPTION 'proj_time_entries priced facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'DRAFT' AND NEW.lifecycle IN ('APPROVED','REJECTED','CANCELLED'))
            OR (OLD.lifecycle = 'APPROVED' AND NEW.lifecycle IN ('PRICED','REJECTED','CANCELLED'))
        ) THEN
            RAISE EXCEPTION 'proj_time_entries lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proj_time_entries_guard ON proj_time_entries;
CREATE TRIGGER proj_time_entries_guard BEFORE UPDATE ON proj_time_entries
    FOR EACH ROW EXECUTE FUNCTION proj_time_entry_guard();

CREATE OR REPLACE FUNCTION proj_recur_template_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proj_recur_templates row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.code <> OLD.code
        OR NEW.book_id <> OLD.book_id
        OR NEW.party_id <> OLD.party_id
        OR NEW.document_kind <> OLD.document_kind
        OR NEW.frequency <> OLD.frequency
        OR NEW.start_date <> OLD.start_date
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proj_recur_templates origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'ACTIVE' AND NEW.lifecycle IN ('SUSPENDED','COMPLETED','CANCELLED'))
            OR (OLD.lifecycle = 'SUSPENDED' AND NEW.lifecycle IN ('ACTIVE','CANCELLED'))
        ) THEN
            RAISE EXCEPTION 'proj_recur_templates lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    -- The schedule cursor never moves backwards.
    IF NEW.next_period_start < OLD.next_period_start THEN
        RAISE EXCEPTION 'proj_recur_templates next_period_start is monotonic';
    END IF;
    IF NEW.generated_count < OLD.generated_count
        OR NEW.renewals_used < OLD.renewals_used
        OR NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'proj_recur_templates counters are monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proj_recur_templates_guard ON proj_recur_templates;
CREATE TRIGGER proj_recur_templates_guard BEFORE UPDATE ON proj_recur_templates
    FOR EACH ROW EXECUTE FUNCTION proj_recur_template_guard();

CREATE OR REPLACE FUNCTION proj_occurrence_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'proj_recur_occurrences row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.template_id <> OLD.template_id
        OR NEW.occurrence_key <> OLD.occurrence_key
        OR NEW.period_start <> OLD.period_start
        OR NEW.period_end <> OLD.period_end
        OR NEW.occurrence_index <> OLD.occurrence_index
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'proj_recur_occurrences origin facts are write-once';
    END IF;
    -- Generated rows are immutable history: the emitted draft + version
    -- + amount can never be rewritten (no retro-rewrite).
    IF OLD.state = 'GENERATED'
        AND (NEW.draft_header_id IS DISTINCT FROM OLD.draft_header_id
             OR NEW.template_version_no IS DISTINCT FROM OLD.template_version_no
             OR NEW.expected_amount IS DISTINCT FROM OLD.expected_amount
             OR NEW.generated_command_id IS DISTINCT FROM OLD.generated_command_id) THEN
        RAISE EXCEPTION 'proj_recur_occurrences generated facts are write-once';
    END IF;
    IF NEW.state <> OLD.state THEN
        IF NOT (
            (OLD.state = 'PENDING' AND NEW.state IN ('GENERATED','SKIPPED','FAILED'))
            OR (OLD.state = 'FAILED' AND NEW.state IN ('PENDING','GENERATED','SKIPPED'))
        ) THEN
            RAISE EXCEPTION 'proj_recur_occurrences state transition % -> % is not permitted',
                OLD.state, NEW.state;
        END IF;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS proj_recur_occurrences_guard ON proj_recur_occurrences;
CREATE TRIGGER proj_recur_occurrences_guard BEFORE UPDATE ON proj_recur_occurrences
    FOR EACH ROW EXECUTE FUNCTION proj_occurrence_guard();

-- Append-only enforcement for the event journals.
DROP TRIGGER IF EXISTS proj_project_events_append ON proj_project_events;
CREATE TRIGGER proj_project_events_append BEFORE UPDATE OR DELETE ON proj_project_events
    FOR EACH ROW EXECUTE FUNCTION proj_append_only();

DROP TRIGGER IF EXISTS proj_budget_events_append ON proj_budget_events;
CREATE TRIGGER proj_budget_events_append BEFORE UPDATE OR DELETE ON proj_budget_events
    FOR EACH ROW EXECUTE FUNCTION proj_append_only();

DROP TRIGGER IF EXISTS proj_commitment_events_append ON proj_commitment_events;
CREATE TRIGGER proj_commitment_events_append BEFORE UPDATE OR DELETE ON proj_commitment_events
    FOR EACH ROW EXECUTE FUNCTION proj_append_only();

DROP TRIGGER IF EXISTS proj_recur_events_append ON proj_recur_events;
CREATE TRIGGER proj_recur_events_append BEFORE UPDATE OR DELETE ON proj_recur_events
    FOR EACH ROW EXECUTE FUNCTION proj_append_only();
