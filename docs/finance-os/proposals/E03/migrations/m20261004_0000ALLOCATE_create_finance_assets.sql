-- E03 — assets, prepaids, accruals and gated lease profiles (tenant schema).
--
--   * `fa_assets` + `fa_asset_components` — the fixed-asset register:
--     acquisition provenance, capitalization date, location/custodian,
--     useful-life/residual policy, depreciation method, journal links.
--   * `fa_deferrals` — prepaid/accrual source contracts (document +
--     coverage + allocation basis; remaining balance is derived).
--   * `fa_leases` + `fa_lease_profiles` — contract/cashflow facts bound to
--     separate policy adapters. Profiles are born DISABLED; only a bound
--     approval + reviewed-fixture digest can enable one.
--   * `fa_schedules` + `fa_schedule_versions` — the versioned schedule:
--     each version is an immutable resolved assumption set (charge lines);
--     assumption changes land as a new version, never a rewrite.
--   * `fa_schedule_occurrences` — the per-book, per-period posting anchor.
--     Identity = (subject via schedule, book, fiscal period,
--     schedule_version, kind). At most one live occurrence per
--     (schedule, book, period, kind); PENDING → POSTED | SUPERSEDED,
--     POSTED → REVERSED. A retry can never repost a posted period.
--   * `fa_journal_links` — append-only provenance: every journal the lane
--     produces links to its subject (and a disposal links the acquisition
--     journal it reverses).
--   * `fa_events` — append-only per-subject event spine.
--
-- Idempotent: CREATE TABLE IF NOT EXISTS / CREATE [UNIQUE] INDEX IF NOT
-- EXISTS / CREATE OR REPLACE FUNCTION / DROP TRIGGER IF EXISTS + CREATE
-- TRIGGER. VARCHAR + CHECK vocabularies (no enum types). No CREATE INDEX
-- CONCURRENTLY (template application wraps in an outer transaction).

-- ---------------------------------------------------------------------------
-- Fixed-asset register (§14.3).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS fa_assets (
    asset_id            UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    code                VARCHAR(64) NOT NULL,
    description         TEXT NOT NULL DEFAULT '',
    asset_class         VARCHAR(32) NOT NULL DEFAULT 'PPE',
    acquisition_source_kind VARCHAR(64) NOT NULL,
    acquisition_source_id   VARCHAR(128) NOT NULL,
    acquisition_date    DATE NOT NULL,
    capitalization_date DATE NOT NULL,
    location            VARCHAR(128) NOT NULL DEFAULT '',
    custodian           VARCHAR(128) NOT NULL DEFAULT '',
    cost                NUMERIC(28,4) NOT NULL,
    residual_value      NUMERIC(28,4) NOT NULL DEFAULT 0,
    currency            VARCHAR(3) NOT NULL,
    useful_life_months  INTEGER NOT NULL,
    method              VARCHAR(32) NOT NULL CHECK (method = 'STRAIGHT_LINE'),
    asset_account       VARCHAR(31) NOT NULL,
    expense_account     VARCHAR(31) NOT NULL,
    acc_dep_account     VARCHAR(31) NOT NULL,
    status              VARCHAR(16) NOT NULL DEFAULT 'REGISTERED'
                        CHECK (status IN ('REGISTERED', 'CAPITALIZED', 'DISPOSED')),
    acquisition_journal_id UUID,
    disposal_journal_id UUID,
    disposed_at         TIMESTAMPTZ,
    created_command_id  UUID NOT NULL,
    created_by_kind     VARCHAR(24) NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code)
);

CREATE TABLE IF NOT EXISTS fa_asset_components (
    component_id        UUID PRIMARY KEY,
    asset_id            UUID NOT NULL REFERENCES fa_assets (asset_id),
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    code                VARCHAR(64) NOT NULL,
    description         TEXT NOT NULL DEFAULT '',
    ordinal             INTEGER NOT NULL,
    cost                NUMERIC(28,4) NOT NULL,
    residual_value      NUMERIC(28,4) NOT NULL DEFAULT 0,
    useful_life_months  INTEGER NOT NULL,
    created_command_id  UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (asset_id, code),
    UNIQUE (asset_id, ordinal)
);

-- ---------------------------------------------------------------------------
-- Prepaid / accrual source records (§14.3).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS fa_deferrals (
    deferral_id         UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    kind                VARCHAR(16) NOT NULL CHECK (kind IN ('PREPAID', 'ACCRUAL')),
    code                VARCHAR(64) NOT NULL,
    description         TEXT NOT NULL DEFAULT '',
    source_kind         VARCHAR(64) NOT NULL,
    source_id           VARCHAR(128) NOT NULL,
    total_amount        NUMERIC(28,4) NOT NULL,
    currency            VARCHAR(3) NOT NULL,
    start_date          DATE NOT NULL,
    period_months       INTEGER NOT NULL,
    allocation_basis    VARCHAR(32) NOT NULL CHECK (allocation_basis = 'STRAIGHT_LINE'),
    balance_account     VARCHAR(31) NOT NULL,
    expense_account     VARCHAR(31) NOT NULL,
    status              VARCHAR(16) NOT NULL DEFAULT 'ACTIVE'
                        CHECK (status IN ('ACTIVE', 'COMPLETE', 'SETTLED')),
    settlement_journal_id UUID,
    created_command_id  UUID NOT NULL,
    created_by_kind     VARCHAR(24) NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code)
);

-- ---------------------------------------------------------------------------
-- Leases: gated policy profiles + contract facts (§14.3 — profiles are
-- explicitly bounded and reviewed; anything else reports unavailable).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS fa_lease_profiles (
    profile_id          UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    code                VARCHAR(64) NOT NULL,
    version             INTEGER NOT NULL DEFAULT 1,
    adapter             VARCHAR(32) NOT NULL,
    status              VARCHAR(16) NOT NULL DEFAULT 'DISABLED'
                        CHECK (status IN ('DISABLED', 'ENABLED')),
    capabilities        JSONB NOT NULL DEFAULT '{}'::jsonb,
    review_evidence_ref VARCHAR(255),
    review_digest       CHAR(64),
    approval_id         UUID,
    enabled_command_id  UUID,
    created_command_id  UUID NOT NULL,
    created_by_kind     VARCHAR(24) NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code, version)
);

CREATE TABLE IF NOT EXISTS fa_leases (
    lease_id            UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    code                VARCHAR(64) NOT NULL,
    description         TEXT NOT NULL DEFAULT '',
    lessor              VARCHAR(128) NOT NULL,
    contract_ref        VARCHAR(128) NOT NULL,
    commencement_date   DATE NOT NULL,
    term_months         INTEGER NOT NULL,
    payment_amount      NUMERIC(28,4) NOT NULL,
    payment_frequency_months INTEGER NOT NULL,
    discount_rate       NUMERIC(18,8) NOT NULL DEFAULT 0,
    currency            VARCHAR(3) NOT NULL,
    features            JSONB NOT NULL DEFAULT '{}'::jsonb,
    profile_id          UUID REFERENCES fa_lease_profiles (profile_id),
    status              VARCHAR(16) NOT NULL DEFAULT 'REGISTERED'
                        CHECK (status IN ('REGISTERED', 'ACTIVE', 'TERMINATED')),
    schedule_id         UUID,
    expense_account     VARCHAR(31) NOT NULL,
    liability_account   VARCHAR(31) NOT NULL,
    created_command_id  UUID NOT NULL,
    created_by_kind     VARCHAR(24) NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, code)
);

-- ---------------------------------------------------------------------------
-- The versioned schedule (one per subject) + immutable assumption versions.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS fa_schedules (
    schedule_id         UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    subject_kind        VARCHAR(16) NOT NULL
                        CHECK (subject_kind IN ('ASSET', 'PREPAID', 'ACCRUAL', 'LEASE')),
    subject_id          UUID NOT NULL,
    source_kind         VARCHAR(32) NOT NULL,
    status              VARCHAR(16) NOT NULL DEFAULT 'ACTIVE'
                        CHECK (status IN ('ACTIVE', 'COMPLETE', 'TERMINATED')),
    current_version     BIGINT NOT NULL DEFAULT 1,
    created_command_id  UUID NOT NULL,
    created_by_kind     VARCHAR(24) NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    UNIQUE (subject_kind, subject_id)
);

CREATE INDEX IF NOT EXISTS fa_schedules_entity_idx
    ON fa_schedules (entity_id, subject_kind);

CREATE TABLE IF NOT EXISTS fa_schedule_versions (
    schedule_version_id UUID PRIMARY KEY,
    schedule_id         UUID NOT NULL REFERENCES fa_schedules (schedule_id),
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    version             INTEGER NOT NULL,
    effective_from      DATE NOT NULL,
    method              VARCHAR(32) NOT NULL,
    spec                JSONB NOT NULL,
    spec_digest         CHAR(64) NOT NULL,
    treatment_map_id    UUID,
    approval_id         UUID,
    created_command_id  UUID NOT NULL,
    created_by_kind     VARCHAR(24) NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (schedule_id, version)
);

CREATE INDEX IF NOT EXISTS fa_schedule_versions_schedule_idx
    ON fa_schedule_versions (schedule_id, version);

-- ---------------------------------------------------------------------------
-- Occurrences — the asset+book+period+schedule_version posting anchor.
--
-- `occurrence_key` is the natural identity string. The full unique index
-- is per-version (history is preserved across revisions); the PARTIAL
-- unique index guarantees one live (PENDING/POSTED) occurrence per
-- (schedule, book, fiscal period, kind) — a retry of a posted period can
-- never land a second journal, and a new version can never repost a
-- posted period.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS fa_schedule_occurrences (
    occurrence_id       UUID PRIMARY KEY,
    occurrence_key      VARCHAR(255) NOT NULL UNIQUE,
    schedule_id         UUID NOT NULL REFERENCES fa_schedules (schedule_id),
    schedule_version_id UUID NOT NULL
                        REFERENCES fa_schedule_versions (schedule_version_id),
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    book_id             UUID NOT NULL REFERENCES books (id),
    fiscal_period_id    UUID NOT NULL REFERENCES fiscal_periods (id),
    seq                 BIGINT NOT NULL,
    kind                VARCHAR(16) NOT NULL CHECK (kind IN ('CHARGE', 'REVERSAL')),
    accounting_date     DATE NOT NULL,
    amount              NUMERIC(28,4) NOT NULL,
    status              VARCHAR(16) NOT NULL DEFAULT 'PENDING'
                        CHECK (status IN ('PENDING', 'POSTED', 'REVERSED', 'SUPERSEDED')),
    journal_id          UUID REFERENCES book_journals (id),
    posted_command_id   UUID,
    posted_at           TIMESTAMPTZ,
    created_command_id  UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (schedule_version_id, book_id, fiscal_period_id, kind)
);

CREATE UNIQUE INDEX IF NOT EXISTS fa_occurrences_live
    ON fa_schedule_occurrences (schedule_id, book_id, fiscal_period_id, kind)
    WHERE status IN ('PENDING', 'POSTED');

CREATE INDEX IF NOT EXISTS fa_occurrences_due_idx
    ON fa_schedule_occurrences (schedule_id, status, accounting_date);
CREATE INDEX IF NOT EXISTS fa_occurrences_entity_idx
    ON fa_schedule_occurrences (entity_id, book_id);

-- ---------------------------------------------------------------------------
-- Journal links + event spine (append-only provenance).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS fa_journal_links (
    journal_id          UUID PRIMARY KEY REFERENCES book_journals (id),
    book_id             UUID NOT NULL REFERENCES books (id),
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    subject_kind        VARCHAR(16) NOT NULL,
    subject_id          UUID NOT NULL,
    link_kind           VARCHAR(24) NOT NULL
                        CHECK (link_kind IN ('ACQUISITION', 'OCCURRENCE', 'IMPAIRMENT',
                                             'DISPOSAL', 'SETTLEMENT')),
    occurrence_id       UUID,
    schedule_id         UUID,
    amount              NUMERIC(28,4),
    reverses_journal_id UUID,
    command_id          UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS fa_journal_links_subject_idx
    ON fa_journal_links (subject_kind, subject_id, link_kind);

CREATE TABLE IF NOT EXISTS fa_events (
    event_id            UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    subject_kind        VARCHAR(16) NOT NULL,
    subject_id          UUID NOT NULL,
    schedule_id         UUID,
    event_kind          VARCHAR(32) NOT NULL,
    event_seq           BIGINT NOT NULL,
    command_id          UUID NOT NULL,
    payload             JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (subject_kind, subject_id, event_seq)
);

-- ---------------------------------------------------------------------------
-- Guards.
--
-- `fa_append_only` — component/version/event/journal-link rows are
-- append-only facts: linked, never rewritten.
--
-- `fa_asset_guard` / `fa_deferral_guard` / `fa_schedule_guard` /
-- `fa_lease_guard` / `fa_profile_guard` / `fa_occurrence_guard` — row
-- updates must advance `row_version` exactly once, keep the natural key
-- frozen, and follow the lifecycle edges. Rows are never deleted.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION fa_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'finance assets pack rows are append-only facts';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS fa_asset_components_append_only ON fa_asset_components;
CREATE TRIGGER fa_asset_components_append_only
    BEFORE UPDATE OR DELETE ON fa_asset_components
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();

DROP TRIGGER IF EXISTS fa_schedule_versions_append_only ON fa_schedule_versions;
CREATE TRIGGER fa_schedule_versions_append_only
    BEFORE UPDATE OR DELETE ON fa_schedule_versions
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();

DROP TRIGGER IF EXISTS fa_events_append_only ON fa_events;
CREATE TRIGGER fa_events_append_only
    BEFORE UPDATE OR DELETE ON fa_events
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();

DROP TRIGGER IF EXISTS fa_journal_links_append_only ON fa_journal_links;
CREATE TRIGGER fa_journal_links_append_only
    BEFORE UPDATE OR DELETE ON fa_journal_links
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();

CREATE OR REPLACE FUNCTION fa_asset_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'fa_assets row_version must advance by one';
    END IF;
    IF NEW.entity_id <> OLD.entity_id OR NEW.code <> OLD.code THEN
        RAISE EXCEPTION 'fa_assets natural key is immutable';
    END IF;
    IF NOT (
        (OLD.status = 'REGISTERED' AND NEW.status IN ('CAPITALIZED', 'DISPOSED'))
        OR (OLD.status = 'CAPITALIZED' AND NEW.status = 'DISPOSED')
        OR (OLD.status = NEW.status)
    ) THEN
        RAISE EXCEPTION 'illegal asset transition % -> %', OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS fa_assets_guard ON fa_assets;
CREATE TRIGGER fa_assets_guard
    BEFORE UPDATE ON fa_assets
    FOR EACH ROW EXECUTE FUNCTION fa_asset_guard();

DROP TRIGGER IF EXISTS fa_assets_no_delete ON fa_assets;
CREATE TRIGGER fa_assets_no_delete
    BEFORE DELETE ON fa_assets
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();

CREATE OR REPLACE FUNCTION fa_deferral_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'fa_deferrals row_version must advance by one';
    END IF;
    IF NEW.entity_id <> OLD.entity_id OR NEW.code <> OLD.code THEN
        RAISE EXCEPTION 'fa_deferrals natural key is immutable';
    END IF;
    IF NOT (
        (OLD.status = 'ACTIVE' AND NEW.status IN ('COMPLETE', 'SETTLED'))
        OR (OLD.status = NEW.status)
    ) THEN
        RAISE EXCEPTION 'illegal deferral transition % -> %', OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS fa_deferrals_guard ON fa_deferrals;
CREATE TRIGGER fa_deferral_guard
    BEFORE UPDATE ON fa_deferrals
    FOR EACH ROW EXECUTE FUNCTION fa_deferral_guard();

DROP TRIGGER IF EXISTS fa_deferrals_no_delete ON fa_deferrals;
CREATE TRIGGER fa_deferrals_no_delete
    BEFORE DELETE ON fa_deferrals
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();

CREATE OR REPLACE FUNCTION fa_schedule_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'fa_schedules row_version must advance by one';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
       OR NEW.subject_kind <> OLD.subject_kind
       OR NEW.subject_id <> OLD.subject_id THEN
        RAISE EXCEPTION 'fa_schedules natural key is immutable';
    END IF;
    IF NEW.current_version < OLD.current_version THEN
        RAISE EXCEPTION 'fa_schedules current_version cannot regress';
    END IF;
    IF NOT (
        (OLD.status = 'ACTIVE' AND NEW.status IN ('COMPLETE', 'TERMINATED'))
        OR (OLD.status = NEW.status)
    ) THEN
        RAISE EXCEPTION 'illegal schedule transition % -> %', OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS fa_schedules_guard ON fa_schedules;
CREATE TRIGGER fa_schedules_guard
    BEFORE UPDATE ON fa_schedules
    FOR EACH ROW EXECUTE FUNCTION fa_schedule_guard();

DROP TRIGGER IF EXISTS fa_schedules_no_delete ON fa_schedules;
CREATE TRIGGER fa_schedules_no_delete
    BEFORE DELETE ON fa_schedules
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();

CREATE OR REPLACE FUNCTION fa_occurrence_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.schedule_id <> OLD.schedule_id
       OR NEW.book_id <> OLD.book_id
       OR NEW.fiscal_period_id <> OLD.fiscal_period_id
       OR NEW.kind <> OLD.kind THEN
        RAISE EXCEPTION 'fa_schedule_occurrences natural key is immutable';
    END IF;
    IF NOT (
        (OLD.status = 'PENDING' AND NEW.status IN ('POSTED', 'SUPERSEDED'))
        OR (OLD.status = 'POSTED' AND NEW.status = 'REVERSED')
    ) THEN
        RAISE EXCEPTION 'illegal occurrence transition % -> %', OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS fa_occurrences_guard ON fa_schedule_occurrences;
CREATE TRIGGER fa_occurrences_guard
    BEFORE UPDATE ON fa_schedule_occurrences
    FOR EACH ROW EXECUTE FUNCTION fa_occurrence_guard();

DROP TRIGGER IF EXISTS fa_occurrences_no_delete ON fa_schedule_occurrences;
CREATE TRIGGER fa_occurrences_no_delete
    BEFORE DELETE ON fa_schedule_occurrences
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();

CREATE OR REPLACE FUNCTION fa_lease_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'fa_leases row_version must advance by one';
    END IF;
    IF NEW.entity_id <> OLD.entity_id OR NEW.code <> OLD.code THEN
        RAISE EXCEPTION 'fa_leases natural key is immutable';
    END IF;
    IF NOT (
        (OLD.status = 'REGISTERED' AND NEW.status IN ('ACTIVE', 'TERMINATED'))
        OR (OLD.status = 'ACTIVE' AND NEW.status = 'TERMINATED')
        OR (OLD.status = NEW.status)
    ) THEN
        RAISE EXCEPTION 'illegal lease transition % -> %', OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS fa_leases_guard ON fa_leases;
CREATE TRIGGER fa_leases_guard
    BEFORE UPDATE ON fa_leases
    FOR EACH ROW EXECUTE FUNCTION fa_lease_guard();

DROP TRIGGER IF EXISTS fa_leases_no_delete ON fa_leases;
CREATE TRIGGER fa_leases_no_delete
    BEFORE DELETE ON fa_leases
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();

CREATE OR REPLACE FUNCTION fa_profile_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'fa_lease_profiles row_version must advance by one';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
       OR NEW.code <> OLD.code
       OR NEW.version <> OLD.version THEN
        RAISE EXCEPTION 'fa_lease_profiles natural key is immutable';
    END IF;
    IF NOT (OLD.status = 'DISABLED' AND NEW.status = 'ENABLED') THEN
        RAISE EXCEPTION 'illegal profile transition % -> %', OLD.status, NEW.status;
    END IF;
    IF NEW.status = 'ENABLED'
       AND (NEW.review_evidence_ref IS NULL OR NEW.review_digest IS NULL) THEN
        RAISE EXCEPTION 'enabling a profile requires the bound review evidence';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS fa_lease_profiles_guard ON fa_lease_profiles;
CREATE TRIGGER fa_lease_profiles_guard
    BEFORE UPDATE ON fa_lease_profiles
    FOR EACH ROW EXECUTE FUNCTION fa_profile_guard();

DROP TRIGGER IF EXISTS fa_lease_profiles_no_delete ON fa_lease_profiles;
CREATE TRIGGER fa_lease_profiles_no_delete
    BEFORE DELETE ON fa_lease_profiles
    FOR EACH ROW EXECUTE FUNCTION fa_append_only();
