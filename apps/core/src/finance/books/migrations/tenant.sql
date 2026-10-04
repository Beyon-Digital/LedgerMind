-- E02 — secondary books and accounting-treatment projection (tenant schema).
--
--   * `books` gains `currency` + `policy_version` — the per-book attributes
--     handoff §5.2 specifies ("each book's own period, currency,
--     accounting-policy version"). PRIMARY books backfill to the entity's
--     functional currency; SECONDARY books always carry both.
--   * `book_treatment_maps` + `book_treatment_rules` — the versioned
--     source→book treatment map (§14.2). One ACTIVE map per
--     (entity, source_kind); versions are immutable facts.
--   * `book_effect_sources` — append-only provenance: every journal the
--     books lane produces links to its business source and the exact
--     treatment-map version (and bound FX rate) that projected it.
--   * `book_initializations` — the declared conversion/opening evidence a
--     secondary book activates under (never an unreviewed copy of primary
--     balances).
--
-- Idempotent: ALTER ... IF NOT EXISTS / CREATE TABLE IF NOT EXISTS /
-- CREATE [UNIQUE] INDEX IF NOT EXISTS / CREATE OR REPLACE FUNCTION /
-- DROP TRIGGER IF EXISTS + CREATE TRIGGER. VARCHAR + CHECK vocabularies
-- (no enum types). No CREATE INDEX CONCURRENTLY (template application
-- wraps in an outer transaction).

-- ---------------------------------------------------------------------------
-- Book currency + accounting-policy version (§5.2's `books` contract).
-- ---------------------------------------------------------------------------

ALTER TABLE books ADD COLUMN IF NOT EXISTS currency VARCHAR(3);
ALTER TABLE books ADD COLUMN IF NOT EXISTS policy_version VARCHAR(64);

-- PRIMARY books settle at the entity's functional currency (the column
-- predates this pack for secondary books only).
UPDATE books b SET currency = p.functional_currency
  FROM legal_entity_profile p
 WHERE b.entity_id = p.entity_id
   AND b.kind = 'PRIMARY'
   AND b.currency IS NULL;

-- ---------------------------------------------------------------------------
-- Accounting-treatment maps — the versioned source→book projection contract.
-- A map row is one immutable version; `status` moves DRAFT → ACTIVE →
-- RETIRED under the row guard, and the partial unique index guarantees at
-- most one ACTIVE map per (entity, source_kind).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS book_treatment_maps (
    treatment_map_id UUID PRIMARY KEY,
    entity_id        UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    source_kind      VARCHAR(64) NOT NULL,
    version          INTEGER NOT NULL,
    status           VARCHAR(16) NOT NULL DEFAULT 'DRAFT'
                     CHECK (status IN ('DRAFT', 'ACTIVE', 'RETIRED')),
    name             VARCHAR(128) NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    created_command_id UUID NOT NULL,
    created_by_kind  VARCHAR(24) NOT NULL,
    created_by_id    UUID NOT NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version      BIGINT NOT NULL DEFAULT 1,
    UNIQUE (entity_id, source_kind, version)
);

CREATE UNIQUE INDEX IF NOT EXISTS book_treatment_maps_one_active
    ON book_treatment_maps (entity_id, source_kind) WHERE status = 'ACTIVE';
CREATE INDEX IF NOT EXISTS book_treatment_maps_entity_idx
    ON book_treatment_maps (entity_id, source_kind, version);

-- ---------------------------------------------------------------------------
-- Treatment rules — one row per (map, book): the treatment this book's
-- projection applies to the shared source lines. `MIRROR` keeps source
-- account numbers; `REMAP` substitutes via `account_map`; `ADJUST` posts
-- the book-only adjustment lines the request supplies for this book.
-- Immutable once written (the map is a version).
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS book_treatment_rules (
    rule_id          UUID PRIMARY KEY,
    treatment_map_id UUID NOT NULL
                     REFERENCES book_treatment_maps (treatment_map_id),
    book_id          UUID NOT NULL REFERENCES books (id),
    ordinal          INTEGER NOT NULL,
    treatment        VARCHAR(16) NOT NULL
                     CHECK (treatment IN ('MIRROR', 'REMAP', 'ADJUST')),
    account_map      JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (treatment_map_id, book_id),
    UNIQUE (treatment_map_id, ordinal)
);

-- ---------------------------------------------------------------------------
-- Effect provenance — every journal this lane projects (primary legs and
-- secondary legs alike) links to the business source, the treatment-map
-- version, the rule, and the bound FX rate version that priced it.
-- Append-only facts; `journal_id` is also the row's primary key.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS book_effect_sources (
    journal_id            UUID PRIMARY KEY REFERENCES book_journals (id),
    book_id               UUID NOT NULL REFERENCES books (id),
    entity_id             UUID NOT NULL
                          REFERENCES legal_entity_profile (entity_id),
    source_kind           VARCHAR(64) NOT NULL,
    source_id             VARCHAR(128) NOT NULL,
    treatment_map_id      UUID,
    treatment_map_version INTEGER,
    rule_id               UUID,
    rate_version_id       UUID,
    rate_id               UUID,
    command_id            UUID NOT NULL,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS book_effect_sources_book_idx
    ON book_effect_sources (book_id, source_kind, source_id);
CREATE INDEX IF NOT EXISTS book_effect_sources_map_idx
    ON book_effect_sources (treatment_map_id) WHERE treatment_map_id IS NOT NULL;

-- ---------------------------------------------------------------------------
-- Book initializations — the declared conversion/opening evidence under
-- which a SECONDARY book goes ACTIVE. The manifest digest binds the exact
-- declared opening state; `approval_id` binds the P10 approval that
-- reviewed it. One applied initialization per book.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS book_initializations (
    initialization_id UUID PRIMARY KEY,
    entity_id         UUID NOT NULL
                      REFERENCES legal_entity_profile (entity_id),
    book_id           UUID NOT NULL REFERENCES books (id),
    procedure         VARCHAR(64) NOT NULL,
    procedure_version VARCHAR(64) NOT NULL,
    manifest_digest   CHAR(64) NOT NULL,
    source_ref        VARCHAR(255) NOT NULL,
    approval_id       UUID NOT NULL,
    status            VARCHAR(16) NOT NULL CHECK (status = 'APPLIED'),
    -- NULL when the declared opening carries no lines (the book opens
    -- with zero balances — still a declared, approved procedure).
    journal_id        UUID REFERENCES book_journals (id),
    created_command_id UUID NOT NULL,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS book_initializations_one_per_book
    ON book_initializations (book_id);

-- ---------------------------------------------------------------------------
-- Guards.
--
-- `books_append_only` — the rules/provenance/initialization tables are
-- append-only facts (facts may be read and linked, never rewritten).
--
-- `books_map_guard` — treatment-map updates must advance `row_version`
-- exactly once, keep the natural key (entity, source_kind, version)
-- frozen, and follow the lifecycle edges DRAFT → ACTIVE|RETIRED and
-- ACTIVE → RETIRED. Maps are never deleted.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION books_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'books pack rows are append-only facts';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS book_treatment_rules_append_only ON book_treatment_rules;
CREATE TRIGGER book_treatment_rules_append_only
    BEFORE UPDATE OR DELETE ON book_treatment_rules
    FOR EACH ROW EXECUTE FUNCTION books_append_only();

DROP TRIGGER IF EXISTS book_effect_sources_append_only ON book_effect_sources;
CREATE TRIGGER book_effect_sources_append_only
    BEFORE UPDATE OR DELETE ON book_effect_sources
    FOR EACH ROW EXECUTE FUNCTION books_append_only();

DROP TRIGGER IF EXISTS book_initializations_append_only ON book_initializations;
CREATE TRIGGER book_initializations_append_only
    BEFORE UPDATE OR DELETE ON book_initializations
    FOR EACH ROW EXECUTE FUNCTION books_append_only();

DROP TRIGGER IF EXISTS book_treatment_maps_no_delete ON book_treatment_maps;
CREATE TRIGGER book_treatment_maps_no_delete
    BEFORE DELETE ON book_treatment_maps
    FOR EACH ROW EXECUTE FUNCTION books_append_only();

CREATE OR REPLACE FUNCTION books_map_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'book_treatment_maps row_version must advance by one';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
       OR NEW.source_kind <> OLD.source_kind
       OR NEW.version <> OLD.version THEN
        RAISE EXCEPTION 'book_treatment_maps natural key is immutable';
    END IF;
    IF NOT (
        (OLD.status = 'DRAFT' AND NEW.status IN ('ACTIVE', 'RETIRED'))
        OR (OLD.status = 'ACTIVE' AND NEW.status = 'RETIRED')
    ) THEN
        RAISE EXCEPTION 'illegal treatment-map transition % -> %', OLD.status, NEW.status;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS book_treatment_maps_guard ON book_treatment_maps;
CREATE TRIGGER book_treatment_maps_guard
    BEFORE UPDATE ON book_treatment_maps
    FOR EACH ROW EXECUTE FUNCTION books_map_guard();
