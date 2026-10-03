-- X05: trusted extension/country-pack manifest + registry (tenant schema,
-- idempotent DDL — DO-block enum-free CHECK vocabulary, IF NOT EXISTS, no
-- CREATE INDEX CONCURRENTLY).
--
-- Three tables:
--   extension_packs             — the versioned pack registry; the stored
--                                 manifest is DATA describing either a
--                                 compiled module already in the binary
--                                 (TRUSTED_MODULE allowlist) or a data-only
--                                 jurisdiction pack (COUNTRY_PACK). There is
--                                 no column that could carry executable code
--                                 or SQL.
--   extension_pack_config_rows  — effective-dated country-pack config
--                                 (tax/reporting/numbering/payment-file) with
--                                 source references + reviewer metadata.
--   extension_activations       — append-only reviewed event log:
--                                 REGISTERED / ACTIVATED / SUSPENDED.
--
-- Guard triggers mirror sibling lanes: frozen identity + row_version CAS on
-- mutable rows; config rows only allow the reviewer-stamp columns to move;
-- the activation log is strictly append-only.

-- ---------------------------------------------------------------------------
-- extension_packs — the pack registry. One row per (entity, pack_id,
-- pack_version); at most one ACTIVATED row per (entity, pack_id) via the
-- partial unique index below.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS extension_packs (
    pack_id         VARCHAR(64) NOT NULL,
    pack_version    VARCHAR(32) NOT NULL,
    entity_id       UUID NOT NULL,
    -- Trust tier — the full vocabulary; no native/third-party variant
    -- exists anywhere in the system.
    kind            VARCHAR(16) NOT NULL
                    CHECK (kind IN ('TRUSTED_MODULE','COUNTRY_PACK')),
    jurisdiction    VARCHAR(10),
    display_name    VARCHAR(128) NOT NULL,
    -- The stored manifest (validated closed-schema at register time).
    manifest        JSONB NOT NULL,
    -- sha256 over canonical JSON — drift detection at re-registration.
    manifest_hash   CHAR(64) NOT NULL,
    state           VARCHAR(16) NOT NULL DEFAULT 'REGISTERED'
                    CHECK (state IN ('REGISTERED','ACTIVATED','SUSPENDED')),
    -- Scope the pack was activated for (SANDBOX | PRODUCTION); NULL
    -- unless state = 'ACTIVATED'.
    activated_scope VARCHAR(16)
                    CHECK (activated_scope IS NULL OR
                           activated_scope IN ('SANDBOX','PRODUCTION')),
    compat_min      INTEGER NOT NULL,
    compat_max      INTEGER NOT NULL,
    -- Reviewer provenance from the activation event (§15.5).
    reviewed_by     VARCHAR(128),
    reviewed_version VARCHAR(32),
    reviewed_at     TIMESTAMPTZ,
    -- Optional P09 evidence-object reference for the activation review.
    evidence_ref    VARCHAR(255),
    created_by      VARCHAR(128) NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version     BIGINT NOT NULL DEFAULT 1 CHECK (row_version > 0),
    PRIMARY KEY (entity_id, pack_id, pack_version),
    CHECK (compat_min >= 1 AND compat_min <= compat_max),
    CHECK ((state = 'ACTIVATED') = (activated_scope IS NOT NULL))
);

-- One ACTIVATED version per (entity, pack_id) — advertisement would
-- otherwise be ambiguous between versions.
CREATE UNIQUE INDEX IF NOT EXISTS extension_packs_one_active
    ON extension_packs (entity_id, pack_id) WHERE state = 'ACTIVATED';

CREATE INDEX IF NOT EXISTS extension_packs_entity
    ON extension_packs (entity_id, state);

-- ---------------------------------------------------------------------------
-- extension_pack_config_rows — effective-dated pack configuration. Each
-- row carries its source reference and, once reviewed, the reviewer
-- stamp. Only the three reviewer columns may ever change post-insert;
-- config history is otherwise append-only.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS extension_pack_config_rows (
    pack_id         VARCHAR(64) NOT NULL,
    pack_version    VARCHAR(32) NOT NULL,
    entity_id       UUID NOT NULL,
    row_key         VARCHAR(96) NOT NULL,
    effective_from  DATE NOT NULL,
    -- The config vocabulary (§15.5): tax / reporting / numbering /
    -- payment-file data — never code, never SQL.
    row_kind        VARCHAR(16) NOT NULL
                    CHECK (row_kind IN ('TAX_RATE','RETURN_FORM','NUMBERING',
                                        'PAYMENT_FILE','REPORTING_MAP')),
    jurisdiction    VARCHAR(10) NOT NULL,
    effective_to    DATE,
    payload         JSONB NOT NULL DEFAULT '{}'::jsonb,
    -- Provenance citation for this row (required — unprovenanced data
    -- cannot enter the registry).
    source_ref      VARCHAR(255) NOT NULL,
    -- Reviewer stamp — set by extensions.config.review (or at write time
    -- when the manifest/append declared reviewed_version). All-or-none:
    -- the three columns move together.
    reviewed_by     VARCHAR(128),
    reviewed_version VARCHAR(32),
    reviewed_at     TIMESTAMPTZ,
    created_by      VARCHAR(128) NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version     BIGINT NOT NULL DEFAULT 1 CHECK (row_version > 0),
    PRIMARY KEY (entity_id, pack_id, pack_version, row_key, effective_from),
    FOREIGN KEY (pack_id, pack_version, entity_id)
        REFERENCES extension_packs (pack_id, pack_version, entity_id),
    CHECK (effective_to IS NULL OR effective_to > effective_from),
    CHECK ((reviewed_by IS NULL) = (reviewed_at IS NULL)),
    CHECK ((reviewed_by IS NULL) = (reviewed_version IS NULL))
);

CREATE INDEX IF NOT EXISTS extension_config_pack
    ON extension_pack_config_rows (entity_id, pack_id, pack_version, row_kind);

-- ---------------------------------------------------------------------------
-- extension_activations — append-only reviewed event log. Registration,
-- every activation, and every suspension land here with reviewer/version
-- provenance and the optional evidence reference.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS extension_activations (
    activation_id   UUID PRIMARY KEY,
    entity_id       UUID NOT NULL,
    pack_id         VARCHAR(64) NOT NULL,
    pack_version    VARCHAR(32) NOT NULL,
    event           VARCHAR(16) NOT NULL
                    CHECK (event IN ('REGISTERED','ACTIVATED','SUSPENDED')),
    scope           VARCHAR(16)
                    CHECK (scope IS NULL OR scope IN ('SANDBOX','PRODUCTION')),
    -- The date the pack is activated for — config coverage is proven
    -- against as_of.
    as_of           DATE,
    -- Highest capability level granted by this activation.
    level_ceiling   VARCHAR(32)
                    CHECK (level_ceiling IS NULL OR level_ceiling IN
                           ('CALCULATION_SUPPORT','RETURN_PREPARATION',
                            'SUBMISSION_ADAPTER','OFFICIAL_SUBMISSION')),
    reviewed_by     VARCHAR(128),
    reviewed_version VARCHAR(32),
    reviewed_at     TIMESTAMPTZ,
    evidence_ref    VARCHAR(255),
    detail          TEXT NOT NULL DEFAULT '',
    command_id      UUID NOT NULL,
    created_by      VARCHAR(128) NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    FOREIGN KEY (pack_id, pack_version, entity_id)
        REFERENCES extension_packs (pack_id, pack_version, entity_id)
);

CREATE INDEX IF NOT EXISTS extension_activations_pack
    ON extension_activations (entity_id, pack_id, pack_version, created_at);

-- ---------------------------------------------------------------------------
-- Row guards: frozen identity + row_version CAS on mutable rows; the
-- activation log is strictly append-only; config rows freeze everything
-- except the reviewer-stamp columns.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION extension_packs_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.entity_id       IS DISTINCT FROM OLD.entity_id
       OR NEW.pack_id      IS DISTINCT FROM OLD.pack_id
       OR NEW.pack_version IS DISTINCT FROM OLD.pack_version
       OR NEW.kind         IS DISTINCT FROM OLD.kind
       OR NEW.jurisdiction IS DISTINCT FROM OLD.jurisdiction
       OR NEW.display_name IS DISTINCT FROM OLD.display_name
       OR NEW.manifest     IS DISTINCT FROM OLD.manifest
       OR NEW.manifest_hash IS DISTINCT FROM OLD.manifest_hash
       OR NEW.compat_min   IS DISTINCT FROM OLD.compat_min
       OR NEW.compat_max   IS DISTINCT FROM OLD.compat_max
       OR NEW.created_by   IS DISTINCT FROM OLD.created_by
       OR NEW.created_at   IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field_violation:extension_packs';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:extension_packs';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS extension_packs_guard ON extension_packs;
CREATE TRIGGER extension_packs_guard BEFORE UPDATE ON extension_packs
    FOR EACH ROW EXECUTE FUNCTION extension_packs_guard();

CREATE OR REPLACE FUNCTION extension_config_rows_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.entity_id       IS DISTINCT FROM OLD.entity_id
       OR NEW.pack_id      IS DISTINCT FROM OLD.pack_id
       OR NEW.pack_version IS DISTINCT FROM OLD.pack_version
       OR NEW.row_key      IS DISTINCT FROM OLD.row_key
       OR NEW.effective_from IS DISTINCT FROM OLD.effective_from
       OR NEW.effective_to IS DISTINCT FROM OLD.effective_to
       OR NEW.row_kind     IS DISTINCT FROM OLD.row_kind
       OR NEW.jurisdiction IS DISTINCT FROM OLD.jurisdiction
       OR NEW.payload      IS DISTINCT FROM OLD.payload
       OR NEW.source_ref   IS DISTINCT FROM OLD.source_ref
       OR NEW.created_by   IS DISTINCT FROM OLD.created_by
       OR NEW.created_at   IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field_violation:extension_pack_config_rows';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:extension_pack_config_rows';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS extension_config_rows_guard ON extension_pack_config_rows;
CREATE TRIGGER extension_config_rows_guard BEFORE UPDATE ON extension_pack_config_rows
    FOR EACH ROW EXECUTE FUNCTION extension_config_rows_guard();

CREATE OR REPLACE FUNCTION extension_config_rows_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:extension_pack_config_rows';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS extension_config_rows_no_delete ON extension_pack_config_rows;
CREATE TRIGGER extension_config_rows_no_delete BEFORE DELETE ON extension_pack_config_rows
    FOR EACH ROW EXECUTE FUNCTION extension_config_rows_append_only();

CREATE OR REPLACE FUNCTION extension_activations_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:extension_activations';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS extension_activations_no_update ON extension_activations;
CREATE TRIGGER extension_activations_no_update BEFORE UPDATE ON extension_activations
    FOR EACH ROW EXECUTE FUNCTION extension_activations_append_only();
DROP TRIGGER IF EXISTS extension_activations_no_delete ON extension_activations;
CREATE TRIGGER extension_activations_no_delete BEFORE DELETE ON extension_activations
    FOR EACH ROW EXECUTE FUNCTION extension_activations_append_only();
