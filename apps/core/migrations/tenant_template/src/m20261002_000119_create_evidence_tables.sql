-- P09 evidence kernel — tenant-scoped DDL (handoff §9).
--
-- Canonical copy: apps/core/src/finance/evidence/migrations/tenant.sql.
-- The controller copies this file byte-identically into the tenant_template
-- migration it allocates; the byte-level copy keeps ddl.rs include_str! and
-- the applied schema in lockstep.
--
-- All DDL is idempotent: enum creates run inside DO blocks that swallow
-- duplicate_object, tables/indexes use IF NOT EXISTS, trigger functions use
-- CREATE OR REPLACE, triggers DROP IF EXISTS before CREATE.

-- ---------------------------------------------------------------------------
-- Typed edge + status vocabularies (§9.4).
DO $$
BEGIN
    CREATE TYPE evidence_link_kind AS ENUM
        ('SUPPORTING', 'DERIVED_FROM', 'APPROVED_BY', 'SUPERSEDES');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$
BEGIN
    CREATE TYPE evidence_link_status AS ENUM ('ASSERTED', 'VERIFIED');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- ---------------------------------------------------------------------------
-- evidence_objects — the write-once "why does this row exist" anchor (§9.3).
-- One row per (entity, content checksum, document_type, book) — the identity
-- is derived, never caller-supplied; re-recording identical content dedupes
-- to this row instead of duplicating it.
CREATE TABLE IF NOT EXISTS evidence_objects (
    evidence_id            UUID         PRIMARY KEY,
    entity_id              UUID         NOT NULL REFERENCES legal_entity_profile(entity_id),
    -- Book-scoped evidence pins a book row; NULL = entity-wide.
    book_id                UUID         REFERENCES books(id),
    document_type          VARCHAR(64)  NOT NULL,
    origin_channel         VARCHAR(16)  NOT NULL
                           CHECK (origin_channel IN ('API','WEB','EMAIL','BATCH_IMPORT','ASYNC')),
    received_at            TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    retention_class        VARCHAR(16)  NOT NULL DEFAULT 'STANDARD'
                           CHECK (retention_class IN ('STANDARD','ACCOUNTING','TRANSIENT')),
    -- Vault anchor (media_objects is the ownership proof for uploaded bytes).
    source_media_object_id UUID         REFERENCES media_objects(id),
    source_bucket          VARCHAR(255) NOT NULL,
    source_object_key      VARCHAR(1024) NOT NULL,
    checksum_sha256        CHAR(64)     NOT NULL,
    -- Declared scope owner tuple — ("entity", entity_id) today; kept general
    -- for future lane-scoped owners.
    source_owner_kind      VARCHAR(16)  NOT NULL,
    source_owner_id        UUID         NOT NULL,
    encryption_status      VARCHAR(16)  NOT NULL DEFAULT 'UNKNOWN'
                           CHECK (encryption_status IN ('UNKNOWN','ENCRYPTED','UNENCRYPTED')),
    scan_status            VARCHAR(16)  NOT NULL DEFAULT 'PENDING'
                           CHECK (scan_status IN ('PENDING','CLEAN','REJECTED','FAILED')),
    detail                 JSONB        NOT NULL DEFAULT '{}'::jsonb,
    -- Legal hold blocks redaction/minimization (§9.5).
    legal_hold             BOOLEAN      NOT NULL DEFAULT FALSE,
    -- Redaction tombstone: set once, never cleared.
    redacted_at            TIMESTAMPTZ,
    redaction_reason       VARCHAR(256),
    created_by_kind        VARCHAR(16)  NOT NULL,
    created_by_id          UUID         NOT NULL,
    created_at             TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    row_version            INTEGER      NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS idx_evidence_objects_scope
    ON evidence_objects (entity_id, created_at DESC, evidence_id DESC);
CREATE INDEX IF NOT EXISTS idx_evidence_objects_checksum
    ON evidence_objects (entity_id, checksum_sha256);

-- ---------------------------------------------------------------------------
-- evidence_versions — successive content versions of one object (§9.3). A
-- new upload/extraction pass appends a version; nothing is edited in place.
CREATE TABLE IF NOT EXISTS evidence_versions (
    version_id       UUID         PRIMARY KEY,
    evidence_id      UUID         NOT NULL REFERENCES evidence_objects(evidence_id),
    entity_id        UUID         NOT NULL,
    version_no       INTEGER      NOT NULL,
    content_checksum CHAR(64)     NOT NULL,
    size_bytes       BIGINT,
    media_object_id  UUID         REFERENCES media_objects(id),
    parser_name      VARCHAR(128),
    parser_version   VARCHAR(64),
    detail           JSONB        NOT NULL DEFAULT '{}'::jsonb,
    created_by_kind  VARCHAR(16)  NOT NULL,
    created_by_id    UUID         NOT NULL,
    created_at       TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    UNIQUE (evidence_id, version_no)
);
CREATE INDEX IF NOT EXISTS idx_evidence_versions_object
    ON evidence_versions (evidence_id, version_no DESC);

-- ---------------------------------------------------------------------------
-- evidence_links — typed, append-only provenance edges (§9.4).
-- (evidence_id, link_kind, target_kind, target_id) is the edge identity;
-- re-asserting the same edge dedupes. ASSERTED → VERIFIED is the only
-- permitted mutation and is trigger-enforced below. Supersession is
-- expressed as a SUPERSEDES edge — never a mutation of the old object.
CREATE TABLE IF NOT EXISTS evidence_links (
    link_id          UUID                  PRIMARY KEY,
    evidence_id      UUID                  NOT NULL REFERENCES evidence_objects(evidence_id),
    entity_id        UUID                  NOT NULL,
    link_kind        evidence_link_kind    NOT NULL,
    target_kind      VARCHAR(32)           NOT NULL
                     CHECK (target_kind IN ('COMMAND_RECEIPT','COMMAND_EFFECT',
                                            'JOURNAL_ENTRY','MEDIA_OBJECT','EVIDENCE_OBJECT')),
    -- COMMAND_EFFECT targets carry the receipt's command_id here; the effect
    -- ordinal rides in detail.effect_index (command_effects has no uuid key).
    target_id        UUID                  NOT NULL,
    status           evidence_link_status  NOT NULL DEFAULT 'ASSERTED',
    asserted_by_kind VARCHAR(16)           NOT NULL,
    asserted_by_id   UUID                  NOT NULL,
    verified_by_kind VARCHAR(16),
    verified_by_id   UUID,
    verified_at      TIMESTAMPTZ,
    detail           JSONB                 NOT NULL DEFAULT '{}'::jsonb,
    created_at       TIMESTAMPTZ           NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_evidence_links_target
    ON evidence_links (target_kind, target_id, created_at DESC, link_id DESC);
CREATE INDEX IF NOT EXISTS idx_evidence_links_evidence
    ON evidence_links (evidence_id, created_at DESC, link_id DESC);

-- ---------------------------------------------------------------------------
-- extraction_runs — parser/model output bound to one evidence version
-- (§9.6). Extracted fields are preserved verbatim; human corrections land in
-- corrected_fields via the single-shot review transition — the original
-- extraction is never overwritten.
CREATE TABLE IF NOT EXISTS extraction_runs (
    run_id              UUID         PRIMARY KEY,
    evidence_id         UUID         NOT NULL REFERENCES evidence_objects(evidence_id),
    evidence_version_id UUID         NOT NULL REFERENCES evidence_versions(version_id),
    entity_id           UUID         NOT NULL,
    parser_name         VARCHAR(128) NOT NULL,
    parser_version      VARCHAR(64)  NOT NULL,
    model_name          VARCHAR(128),
    model_version       VARCHAR(64),
    status              VARCHAR(16)  NOT NULL DEFAULT 'COMPLETED'
                        CHECK (status IN ('COMPLETED','PARTIAL','FAILED')),
    extracted_fields    JSONB        NOT NULL DEFAULT '{}'::jsonb,
    field_confidences   JSONB        NOT NULL DEFAULT '{}'::jsonb,
    source_refs         JSONB        NOT NULL DEFAULT '[]'::jsonb,
    warnings            JSONB        NOT NULL DEFAULT '[]'::jsonb,
    -- Review material — NULL until the single review lands.
    corrected_fields    JSONB,
    review_decision     VARCHAR(16)
                        CHECK (review_decision IN ('CONFIRMED','CORRECTED','REJECTED')),
    reviewed_by_kind    VARCHAR(16),
    reviewed_by_id      UUID,
    reviewed_at         TIMESTAMPTZ,
    created_by_kind     VARCHAR(16)  NOT NULL,
    created_by_id       UUID         NOT NULL,
    created_at          TIMESTAMPTZ  NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_extraction_runs_evidence
    ON extraction_runs (evidence_id, created_at DESC, run_id DESC);
CREATE INDEX IF NOT EXISTS idx_extraction_runs_version
    ON extraction_runs (evidence_version_id);

-- ---------------------------------------------------------------------------
-- Write-once enforcement (§9.3/§9.5). Triggers, not conventions: the DB
-- refuses payload mutation and deletion even for hand-run SQL.

CREATE OR REPLACE FUNCTION evidence_objects_write_once() RETURNS trigger AS $fn$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'evidence_objects are write-once; redact, never delete';
    END IF;
    IF NEW.evidence_id IS DISTINCT FROM OLD.evidence_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.book_id IS DISTINCT FROM OLD.book_id
       OR NEW.document_type IS DISTINCT FROM OLD.document_type
       OR NEW.origin_channel IS DISTINCT FROM OLD.origin_channel
       OR NEW.received_at IS DISTINCT FROM OLD.received_at
       OR NEW.retention_class IS DISTINCT FROM OLD.retention_class
       OR NEW.source_media_object_id IS DISTINCT FROM OLD.source_media_object_id
       OR NEW.source_bucket IS DISTINCT FROM OLD.source_bucket
       OR NEW.source_object_key IS DISTINCT FROM OLD.source_object_key
       OR NEW.checksum_sha256 IS DISTINCT FROM OLD.checksum_sha256
       OR NEW.source_owner_kind IS DISTINCT FROM OLD.source_owner_kind
       OR NEW.source_owner_id IS DISTINCT FROM OLD.source_owner_id
       OR NEW.detail IS DISTINCT FROM OLD.detail
       OR NEW.created_by_kind IS DISTINCT FROM OLD.created_by_kind
       OR NEW.created_by_id IS DISTINCT FROM OLD.created_by_id
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'evidence payload columns are write-once';
    END IF;
    -- The redaction tombstone is terminal.
    IF NEW.redacted_at IS DISTINCT FROM OLD.redacted_at AND OLD.redacted_at IS NOT NULL THEN
        RAISE EXCEPTION 'redaction is terminal';
    END IF;
    IF NEW.redaction_reason IS DISTINCT FROM OLD.redaction_reason
       AND OLD.redaction_reason IS NOT NULL THEN
        RAISE EXCEPTION 'redaction is terminal';
    END IF;
    IF NEW.row_version IS DISTINCT FROM OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version must increment by one';
    END IF;
    RETURN NEW;
END;
$fn$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS evidence_objects_write_once ON evidence_objects;
CREATE TRIGGER evidence_objects_write_once
    BEFORE UPDATE OR DELETE ON evidence_objects
    FOR EACH ROW EXECUTE FUNCTION evidence_objects_write_once();

CREATE OR REPLACE FUNCTION evidence_versions_append_only() RETURNS trigger AS $fn$
BEGIN
    RAISE EXCEPTION 'evidence_versions are append-only';
END;
$fn$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS evidence_versions_append_only ON evidence_versions;
CREATE TRIGGER evidence_versions_append_only
    BEFORE UPDATE OR DELETE ON evidence_versions
    FOR EACH ROW EXECUTE FUNCTION evidence_versions_append_only();

CREATE OR REPLACE FUNCTION evidence_links_append_only() RETURNS trigger AS $fn$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'evidence_links are append-only; supersede, never delete';
    END IF;
    IF NEW.link_id IS DISTINCT FROM OLD.link_id
       OR NEW.evidence_id IS DISTINCT FROM OLD.evidence_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.link_kind IS DISTINCT FROM OLD.link_kind
       OR NEW.target_kind IS DISTINCT FROM OLD.target_kind
       OR NEW.target_id IS DISTINCT FROM OLD.target_id
       OR NEW.asserted_by_kind IS DISTINCT FROM OLD.asserted_by_kind
       OR NEW.asserted_by_id IS DISTINCT FROM OLD.asserted_by_id
       OR NEW.detail IS DISTINCT FROM OLD.detail
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'evidence_links edge identity is append-only';
    END IF;
    IF NOT (OLD.status = 'ASSERTED' AND NEW.status = 'VERIFIED'
            AND OLD.verified_at IS NULL AND NEW.verified_at IS NOT NULL) THEN
        RAISE EXCEPTION 'evidence_links status may only transition ASSERTED to VERIFIED';
    END IF;
    RETURN NEW;
END;
$fn$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS evidence_links_append_only ON evidence_links;
CREATE TRIGGER evidence_links_append_only
    BEFORE UPDATE OR DELETE ON evidence_links
    FOR EACH ROW EXECUTE FUNCTION evidence_links_append_only();

CREATE OR REPLACE FUNCTION extraction_runs_write_once() RETURNS trigger AS $fn$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'extraction_runs are append-only';
    END IF;
    IF NEW.run_id IS DISTINCT FROM OLD.run_id
       OR NEW.evidence_id IS DISTINCT FROM OLD.evidence_id
       OR NEW.evidence_version_id IS DISTINCT FROM OLD.evidence_version_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.parser_name IS DISTINCT FROM OLD.parser_name
       OR NEW.parser_version IS DISTINCT FROM OLD.parser_version
       OR NEW.model_name IS DISTINCT FROM OLD.model_name
       OR NEW.model_version IS DISTINCT FROM OLD.model_version
       OR NEW.status IS DISTINCT FROM OLD.status
       OR NEW.extracted_fields IS DISTINCT FROM OLD.extracted_fields
       OR NEW.field_confidences IS DISTINCT FROM OLD.field_confidences
       OR NEW.source_refs IS DISTINCT FROM OLD.source_refs
       OR NEW.warnings IS DISTINCT FROM OLD.warnings
       OR NEW.created_by_kind IS DISTINCT FROM OLD.created_by_kind
       OR NEW.created_by_id IS DISTINCT FROM OLD.created_by_id
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'extraction output columns are write-once';
    END IF;
    -- One review only, and it must actually land the review columns.
    IF OLD.reviewed_at IS NOT NULL THEN
        RAISE EXCEPTION 'extraction_runs may be reviewed once';
    END IF;
    IF NEW.reviewed_at IS NULL OR NEW.review_decision IS NULL THEN
        RAISE EXCEPTION 'review update must set reviewed_at and review_decision';
    END IF;
    RETURN NEW;
END;
$fn$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS extraction_runs_write_once ON extraction_runs;
CREATE TRIGGER extraction_runs_write_once
    BEFORE UPDATE OR DELETE ON extraction_runs
    FOR EACH ROW EXECUTE FUNCTION extraction_runs_write_once();
