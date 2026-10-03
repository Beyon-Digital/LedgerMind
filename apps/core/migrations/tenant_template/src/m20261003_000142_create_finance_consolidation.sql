-- E06 — Consolidation runs, source manifests and eliminations (tenant
-- schema).
--
--   * `cons_groups` — group-level reporting config anchored to the
--     consolidating legal entity: reporting currency, pinned rate set,
--     rounding account, and the group-journal numbering head.
--   * `cons_group_members` — declared subsidiary sources, each carrying
--     its recorded read-grant (the granting principal's own ACTIVE
--     `entity_memberships` row on the source + authorization_version).
--     A group can never read a plane its members could not; a grant that
--     stops resolving makes the source MISSING — never silently skipped.
--   * `cons_mappings` — per-source chart mappings into group account
--     numbers.
--   * `cons_elimination_rules` — reviewed elimination rules (DRAFT →
--     ACTIVE by a DIFFERENT principal → RETIRED). v1 supports
--     IC_DUE_TO_DUE_FROM only.
--   * `cons_runs` + `cons_run_sources` — terminal runs and their
--     explicit source manifest (every entity/book cutoff + version +
--     observed watermark), append-only facts.
--   * `cons_journals` + `cons_journal_lines` — the separate
--     consolidation read model on the GROUP plane only. Translated
--     source lines and elimination legs carry full lineage
--     (source_entity/book/journal/line ids) for drilldown.
--   * `cons_elimination_entries` — the matched/unmatched disposition of
--     every intercompany correlation observed across member planes.
--
-- The consolidation read model NEVER writes subsidiary ledgers:
-- elimination and translation journals exist only in cons_* tables on
-- the consolidating tenant.
--
-- Idempotent: CREATE TABLE IF NOT EXISTS / CREATE INDEX IF NOT EXISTS /
-- DROP TRIGGER IF EXISTS + CREATE TRIGGER / CREATE OR REPLACE FUNCTION.
-- VARCHAR + CHECK vocabularies (no enum types). No CREATE INDEX
-- CONCURRENTLY (template application wraps in an outer transaction).

-- ---------------------------------------------------------------------------
-- cons_groups — the consolidation book's anchor config.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS cons_groups (
    cons_group_id      UUID PRIMARY KEY,
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile(entity_id),
    code               VARCHAR(32) NOT NULL,
    name               VARCHAR(255) NOT NULL,
    reporting_currency CHAR(3) NOT NULL,
    -- Pinned fx_rate_versions row on THIS plane — every non-identity
    -- translation in a run binds this set exactly.
    rate_version_id    UUID NULL,
    rounding_account   VARCHAR(31) NULL,
    status             VARCHAR(16) NOT NULL DEFAULT 'DRAFT'
                       CHECK (status IN ('DRAFT','ACTIVE','ARCHIVED')),
    -- Group journal numbering head — the run takes this row FOR UPDATE
    -- and numbers its journals from it (the documented business-aggregate
    -- lock position).
    next_group_seq     BIGINT NOT NULL DEFAULT 1,
    version            BIGINT NOT NULL DEFAULT 1,
    created_by         UUID NOT NULL,
    created_command_id UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, code),
    CHECK (next_group_seq > 0),
    CHECK (version > 0)
);

-- ---------------------------------------------------------------------------
-- cons_group_members — declared sources with their recorded read-grants.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS cons_group_members (
    member_id                  UUID PRIMARY KEY,
    cons_group_id              UUID NOT NULL REFERENCES cons_groups(cons_group_id),
    source_entity_id           UUID NOT NULL,
    source_tenant_id           UUID NOT NULL,
    source_book_id             UUID NOT NULL,
    ownership_pct              NUMERIC(9,6) NOT NULL,
    effective_from             DATE NOT NULL,
    effective_to               DATE NULL,
    included                   BOOLEAN NOT NULL DEFAULT TRUE,
    status                     VARCHAR(16) NOT NULL DEFAULT 'ACTIVE'
                               CHECK (status IN ('ACTIVE','REMOVED')),
    authorized_by              UUID NOT NULL,
    authorized_principal_kind  VARCHAR(24) NOT NULL,
    authorized_membership_id   UUID NOT NULL,
    authorized_version         INTEGER NOT NULL,
    version                    BIGINT NOT NULL DEFAULT 1,
    created_command_id         UUID NOT NULL,
    created_at                 TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at                 TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (cons_group_id, source_entity_id),
    CHECK (ownership_pct > 0 AND ownership_pct <= 100),
    CHECK (version > 0)
);
CREATE INDEX IF NOT EXISTS idx_cons_members_group
    ON cons_group_members (cons_group_id, status);

-- ---------------------------------------------------------------------------
-- cons_mappings — source chart → group chart.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS cons_mappings (
    cons_group_id          UUID NOT NULL REFERENCES cons_groups(cons_group_id),
    source_entity_id       UUID NOT NULL,
    source_account_number  VARCHAR(31) NOT NULL,
    group_account_number   VARCHAR(31) NOT NULL,
    status                 VARCHAR(16) NOT NULL DEFAULT 'ACTIVE'
                           CHECK (status IN ('ACTIVE','RETIRED')),
    version                BIGINT NOT NULL DEFAULT 1,
    created_by             UUID NOT NULL,
    created_command_id     UUID NOT NULL,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (cons_group_id, source_entity_id, source_account_number),
    CHECK (version > 0)
);

-- ---------------------------------------------------------------------------
-- cons_elimination_rules — reviewed elimination configuration.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS cons_elimination_rules (
    rule_id                 UUID PRIMARY KEY,
    cons_group_id           UUID NOT NULL REFERENCES cons_groups(cons_group_id),
    kind                    VARCHAR(32) NOT NULL CHECK (kind IN ('IC_DUE_TO_DUE_FROM')),
    due_to_group_account    VARCHAR(31) NOT NULL,
    due_from_group_account  VARCHAR(31) NOT NULL,
    status                  VARCHAR(16) NOT NULL DEFAULT 'DRAFT'
                            CHECK (status IN ('DRAFT','ACTIVE','RETIRED')),
    created_by              UUID NOT NULL,
    created_command_id      UUID NOT NULL,
    reviewed_by             UUID NULL,
    reviewed_command_id     UUID NULL,
    version                 BIGINT NOT NULL DEFAULT 1,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (version > 0),
    CHECK (due_to_group_account <> due_from_group_account)
);
CREATE INDEX IF NOT EXISTS idx_cons_elim_rules_group
    ON cons_elimination_rules (cons_group_id, status);

-- ---------------------------------------------------------------------------
-- cons_runs — terminal consolidation runs (append-only facts).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS cons_runs (
    run_id              UUID PRIMARY KEY,
    cons_group_id       UUID NOT NULL REFERENCES cons_groups(cons_group_id),
    cutoff_date         DATE NOT NULL,
    state               VARCHAR(16) NOT NULL CHECK (state IN ('COMPLETE','INCOMPLETE')),
    reporting_currency  CHAR(3) NOT NULL,
    rate_version_id     UUID NULL,
    blockers            JSONB NOT NULL DEFAULT '[]'::jsonb,
    manifest_digest     VARCHAR(64) NOT NULL,
    source_count        INTEGER NOT NULL DEFAULT 0,
    journal_count       INTEGER NOT NULL DEFAULT 0,
    line_count          INTEGER NOT NULL DEFAULT 0,
    elimination_count   INTEGER NOT NULL DEFAULT 0,
    created_command_id  UUID NOT NULL,
    created_by          UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (source_count >= 0),
    CHECK (journal_count >= 0),
    CHECK (line_count >= 0),
    CHECK (elimination_count >= 0)
);
CREATE INDEX IF NOT EXISTS idx_cons_runs_group
    ON cons_runs (cons_group_id, created_at);

-- ---------------------------------------------------------------------------
-- cons_run_sources — the run's explicit source manifest: every member's
-- cutoff, observed book-head watermark, book/entity versions, recorded
-- grant, and status. THIS is the no-fake-completeness record.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS cons_run_sources (
    run_id                   UUID NOT NULL REFERENCES cons_runs(run_id),
    member_id                UUID NOT NULL,
    source_entity_id         UUID NOT NULL,
    source_tenant_id         UUID NULL,
    source_book_id           UUID NOT NULL,
    status                   VARCHAR(16) NOT NULL
                             CHECK (status IN ('INCLUDED','EXCLUDED','MISSING','STALE','BLOCKED')),
    reason                   VARCHAR(64) NULL,
    cutoff_date              DATE NOT NULL,
    head_seq                 BIGINT NULL,
    book_kind                VARCHAR(16) NULL,
    book_lifecycle           VARCHAR(16) NULL,
    book_version             INTEGER NULL,
    book_currency            CHAR(3) NULL,
    book_policy_version      VARCHAR(64) NULL,
    entity_config_version    INTEGER NULL,
    authorized_membership_id UUID NULL,
    authorized_version       INTEGER NULL,
    mapping_digest           VARCHAR(64) NULL,
    journals_read            INTEGER NOT NULL DEFAULT 0,
    lines_read               INTEGER NOT NULL DEFAULT 0,
    ic_rows_read             INTEGER NOT NULL DEFAULT 0,
    observed_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (run_id, source_entity_id),
    CHECK (journals_read >= 0),
    CHECK (lines_read >= 0),
    CHECK (ic_rows_read >= 0)
);

-- ---------------------------------------------------------------------------
-- cons_journals / cons_journal_lines — the separate consolidation read
-- model (never book_journals; never a subsidiary plane).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS cons_journals (
    cons_journal_id   UUID PRIMARY KEY,
    run_id            UUID NOT NULL REFERENCES cons_runs(run_id),
    cons_group_id     UUID NOT NULL REFERENCES cons_groups(cons_group_id),
    group_seq         BIGINT NOT NULL,
    journal_kind      VARCHAR(16) NOT NULL CHECK (journal_kind IN ('SOURCE','ELIMINATION')),
    source_entity_id  UUID NULL,
    source_book_id    UUID NULL,
    source_journal_id UUID NULL,
    description       TEXT NOT NULL DEFAULT '',
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (cons_group_id, group_seq),
    CHECK (group_seq > 0)
);
CREATE INDEX IF NOT EXISTS idx_cons_journals_run
    ON cons_journals (run_id);
CREATE INDEX IF NOT EXISTS idx_cons_journals_source
    ON cons_journals (source_entity_id, source_journal_id);

CREATE TABLE IF NOT EXISTS cons_journal_lines (
    cons_line_id          UUID PRIMARY KEY,
    cons_journal_id       UUID NOT NULL REFERENCES cons_journals(cons_journal_id),
    run_id                UUID NOT NULL REFERENCES cons_runs(run_id),
    ordinal               INTEGER NOT NULL,
    line_kind             VARCHAR(16) NOT NULL
                          CHECK (line_kind IN ('TRANSLATED','ELIMINATION','ROUNDING')),
    group_account_number  VARCHAR(31) NOT NULL,
    debit_amount          NUMERIC(28,4) NOT NULL DEFAULT 0.0000,
    credit_amount         NUMERIC(28,4) NOT NULL DEFAULT 0.0000,
    currency              CHAR(3) NOT NULL,
    source_entity_id      UUID NULL,
    source_book_id        UUID NULL,
    source_journal_id     UUID NULL,
    source_line_id        UUID NULL,
    source_account_number VARCHAR(31) NULL,
    source_debit          NUMERIC(28,4) NULL,
    source_credit         NUMERIC(28,4) NULL,
    source_currency       CHAR(3) NULL,
    rate_version_id       UUID NULL,
    rate_id               UUID NULL,
    detail                JSONB NOT NULL DEFAULT '{}'::jsonb,
    posted_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (debit_amount >= 0 AND credit_amount >= 0
           AND NOT (debit_amount > 0 AND credit_amount > 0)),
    UNIQUE (cons_journal_id, ordinal)
);
CREATE INDEX IF NOT EXISTS idx_cons_lines_journal
    ON cons_journal_lines (cons_journal_id);
CREATE INDEX IF NOT EXISTS idx_cons_lines_source
    ON cons_journal_lines (source_journal_id);
CREATE INDEX IF NOT EXISTS idx_cons_lines_account
    ON cons_journal_lines (group_account_number);

-- ---------------------------------------------------------------------------
-- cons_elimination_entries — disposition of every intercompany
-- correlation observed across member planes for the run's window.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS cons_elimination_entries (
    elimination_id    UUID PRIMARY KEY,
    run_id            UUID NOT NULL REFERENCES cons_runs(run_id),
    cons_group_id     UUID NOT NULL REFERENCES cons_groups(cons_group_id),
    rule_id           UUID NULL,
    correlation_id    VARCHAR(64) NOT NULL,
    entity_a          UUID NOT NULL,
    entity_b          UUID NOT NULL,
    operation_id_a    UUID NULL,
    operation_id_b    UUID NULL,
    cons_journal_id   UUID NULL,
    status            VARCHAR(16) NOT NULL
                      CHECK (status IN ('ELIMINATED','UNRESOLVED','NEUTRAL')),
    reason            VARCHAR(64) NULL,
    amount_reporting  NUMERIC(28,4) NULL,
    detail            JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (run_id, correlation_id)
);
CREATE INDEX IF NOT EXISTS idx_cons_elim_run
    ON cons_elimination_entries (run_id, status);

-- ---------------------------------------------------------------------------
-- Guards — config tables: row_version CAS + frozen identities + lifecycle
-- edges + write-once review stamps. Fact tables (runs, manifest, read
-- model, elimination entries): append-only — UPDATE and DELETE denied.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION cons_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION cons_group_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.version <> OLD.version + 1 THEN
        RAISE EXCEPTION 'row_version_cas:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.cons_group_id IS DISTINCT FROM OLD.cons_group_id
        OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
        OR NEW.code IS DISTINCT FROM OLD.code
        OR NEW.reporting_currency IS DISTINCT FROM OLD.reporting_currency
        OR NEW.created_by IS DISTINCT FROM OLD.created_by
        OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
        OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.status IS DISTINCT FROM OLD.status THEN
        IF OLD.status = 'ARCHIVED'
            OR NOT ((OLD.status = 'DRAFT' AND NEW.status = 'ACTIVE')
                 OR (OLD.status IN ('DRAFT','ACTIVE') AND NEW.status = 'ARCHIVED')) THEN
            RAISE EXCEPTION 'lifecycle_edge:% -> %', OLD.status, NEW.status
                USING ERRCODE = 'P0001';
        END IF;
    END IF;
    -- The journal numbering head only moves forward.
    IF NEW.next_group_seq < OLD.next_group_seq THEN
        RAISE EXCEPTION 'head_regressed:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION cons_member_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.version <> OLD.version + 1 THEN
        RAISE EXCEPTION 'row_version_cas:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.member_id IS DISTINCT FROM OLD.member_id
        OR NEW.cons_group_id IS DISTINCT FROM OLD.cons_group_id
        OR NEW.source_entity_id IS DISTINCT FROM OLD.source_entity_id
        OR NEW.source_book_id IS DISTINCT FROM OLD.source_book_id
        OR NEW.ownership_pct IS DISTINCT FROM OLD.ownership_pct
        OR NEW.authorized_by IS DISTINCT FROM OLD.authorized_by
        OR NEW.authorized_principal_kind IS DISTINCT FROM OLD.authorized_principal_kind
        OR NEW.authorized_membership_id IS DISTINCT FROM OLD.authorized_membership_id
        OR NEW.authorized_version IS DISTINCT FROM OLD.authorized_version
        OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
        OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.status IS DISTINCT FROM OLD.status
        AND NOT (OLD.status = 'ACTIVE' AND NEW.status = 'REMOVED') THEN
        RAISE EXCEPTION 'lifecycle_edge:% -> %', OLD.status, NEW.status
            USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION cons_mapping_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.version <> OLD.version + 1 THEN
        RAISE EXCEPTION 'row_version_cas:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.cons_group_id IS DISTINCT FROM OLD.cons_group_id
        OR NEW.source_entity_id IS DISTINCT FROM OLD.source_entity_id
        OR NEW.source_account_number IS DISTINCT FROM OLD.source_account_number
        OR NEW.created_by IS DISTINCT FROM OLD.created_by
        OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
        OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.status IS DISTINCT FROM OLD.status
        AND NOT ((OLD.status = 'ACTIVE' AND NEW.status = 'RETIRED')
              OR (OLD.status = 'RETIRED' AND NEW.status = 'ACTIVE')) THEN
        RAISE EXCEPTION 'lifecycle_edge:% -> %', OLD.status, NEW.status
            USING ERRCODE = 'P0001';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION cons_rule_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.version <> OLD.version + 1 THEN
        RAISE EXCEPTION 'row_version_cas:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.rule_id IS DISTINCT FROM OLD.rule_id
        OR NEW.cons_group_id IS DISTINCT FROM OLD.cons_group_id
        OR NEW.kind IS DISTINCT FROM OLD.kind
        OR NEW.due_to_group_account IS DISTINCT FROM OLD.due_to_group_account
        OR NEW.due_from_group_account IS DISTINCT FROM OLD.due_from_group_account
        OR NEW.created_by IS DISTINCT FROM OLD.created_by
        OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
        OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF OLD.reviewed_by IS NOT NULL
        AND NEW.reviewed_by IS DISTINCT FROM OLD.reviewed_by THEN
        RAISE EXCEPTION 'reviewed_frozen:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.status IS DISTINCT FROM OLD.status THEN
        IF NOT (
            (OLD.status = 'DRAFT' AND NEW.status IN ('ACTIVE','RETIRED'))
         OR (OLD.status = 'ACTIVE' AND NEW.status = 'RETIRED')) THEN
            RAISE EXCEPTION 'lifecycle_edge:% -> %', OLD.status, NEW.status
                USING ERRCODE = 'P0001';
        END IF;
        -- A rule can only arm with a recorded distinct reviewer.
        IF NEW.status = 'ACTIVE'
            AND (NEW.reviewed_by IS NULL OR NEW.reviewed_by = NEW.created_by) THEN
            RAISE EXCEPTION 'review_required:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
        END IF;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS cons_groups_delete_guard ON cons_groups;
CREATE TRIGGER cons_groups_delete_guard BEFORE DELETE
    ON cons_groups FOR EACH ROW EXECUTE FUNCTION cons_append_only();
DROP TRIGGER IF EXISTS cons_groups_state_guard ON cons_groups;
CREATE TRIGGER cons_groups_state_guard BEFORE UPDATE
    ON cons_groups FOR EACH ROW EXECUTE FUNCTION cons_group_guard();

DROP TRIGGER IF EXISTS cons_members_delete_guard ON cons_group_members;
CREATE TRIGGER cons_members_delete_guard BEFORE DELETE
    ON cons_group_members FOR EACH ROW EXECUTE FUNCTION cons_append_only();
DROP TRIGGER IF EXISTS cons_members_state_guard ON cons_group_members;
CREATE TRIGGER cons_members_state_guard BEFORE UPDATE
    ON cons_group_members FOR EACH ROW EXECUTE FUNCTION cons_member_guard();

DROP TRIGGER IF EXISTS cons_mappings_delete_guard ON cons_mappings;
CREATE TRIGGER cons_mappings_delete_guard BEFORE DELETE
    ON cons_mappings FOR EACH ROW EXECUTE FUNCTION cons_append_only();
DROP TRIGGER IF EXISTS cons_mappings_state_guard ON cons_mappings;
CREATE TRIGGER cons_mappings_state_guard BEFORE UPDATE
    ON cons_mappings FOR EACH ROW EXECUTE FUNCTION cons_mapping_guard();

DROP TRIGGER IF EXISTS cons_rules_delete_guard ON cons_elimination_rules;
CREATE TRIGGER cons_rules_delete_guard BEFORE DELETE
    ON cons_elimination_rules FOR EACH ROW EXECUTE FUNCTION cons_append_only();
DROP TRIGGER IF EXISTS cons_rules_state_guard ON cons_elimination_rules;
CREATE TRIGGER cons_rules_state_guard BEFORE UPDATE
    ON cons_elimination_rules FOR EACH ROW EXECUTE FUNCTION cons_rule_guard();

-- Fact tables are append-only: no UPDATE, no DELETE, ever.
DROP TRIGGER IF EXISTS cons_runs_no_update ON cons_runs;
CREATE TRIGGER cons_runs_no_update BEFORE UPDATE OR DELETE
    ON cons_runs FOR EACH ROW EXECUTE FUNCTION cons_append_only();
DROP TRIGGER IF EXISTS cons_run_sources_no_update ON cons_run_sources;
CREATE TRIGGER cons_run_sources_no_update BEFORE UPDATE OR DELETE
    ON cons_run_sources FOR EACH ROW EXECUTE FUNCTION cons_append_only();
DROP TRIGGER IF EXISTS cons_journals_no_update ON cons_journals;
CREATE TRIGGER cons_journals_no_update BEFORE UPDATE OR DELETE
    ON cons_journals FOR EACH ROW EXECUTE FUNCTION cons_append_only();
DROP TRIGGER IF EXISTS cons_journal_lines_no_update ON cons_journal_lines;
CREATE TRIGGER cons_journal_lines_no_update BEFORE UPDATE OR DELETE
    ON cons_journal_lines FOR EACH ROW EXECUTE FUNCTION cons_append_only();
DROP TRIGGER IF EXISTS cons_elim_entries_no_update ON cons_elimination_entries;
CREATE TRIGGER cons_elim_entries_no_update BEFORE UPDATE OR DELETE
    ON cons_elimination_entries FOR EACH ROW EXECUTE FUNCTION cons_append_only();
