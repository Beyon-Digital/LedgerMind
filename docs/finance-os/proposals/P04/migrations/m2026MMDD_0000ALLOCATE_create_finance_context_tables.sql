-- P04: book/calendar/dimension + entity profile tables (tenant schema).
-- Canonical DDL — included verbatim by the proposed tenant_template
-- migration and the container test harness (include_str!). All objects are
-- created inside the tenant schema (search_path is already set by the
-- migration runner); uuid_generate_v4() resolves via `, public` on the path.

-- ---------------------------------------------------------------------------
-- legal_entity_profile: one row per tenant — the entity anchor (§5.2).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS legal_entity_profile (
    entity_id            UUID PRIMARY KEY,
    display_name         VARCHAR(255) NOT NULL,
    legal_name           VARCHAR(255) NOT NULL,
    functional_currency  CHAR(3)      NOT NULL,
    accounting_timezone  VARCHAR(64)  NOT NULL DEFAULT 'UTC',
    profile_kind         VARCHAR(64)  NOT NULL DEFAULT 'GENERIC_SME',
    profile_version      VARCHAR(32)  NOT NULL DEFAULT '1',
    country_pack_version VARCHAR(32)  NOT NULL DEFAULT '',
    primary_book_id      UUID         NULL,
    first_posted_at      TIMESTAMPTZ  NULL,
    migration_state      VARCHAR(32)  NOT NULL DEFAULT 'ACTIVE',
    version              INTEGER      NOT NULL DEFAULT 1,
    created_at           TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    updated_at           TIMESTAMPTZ  NOT NULL DEFAULT NOW()
);

-- ---------------------------------------------------------------------------
-- books: named journal/ledger contexts; exactly one ACTIVE PRIMARY per
-- entity enforced by the partial unique index below.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS books (
    id         UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    entity_id  UUID         NOT NULL REFERENCES legal_entity_profile(entity_id),
    code       VARCHAR(32)  NOT NULL,
    name       VARCHAR(255) NOT NULL,
    kind       VARCHAR(16)  NOT NULL CHECK (kind IN ('PRIMARY','SECONDARY')),
    lifecycle  VARCHAR(16)  NOT NULL DEFAULT 'DRAFT'
               CHECK (lifecycle IN ('DRAFT','ACTIVE','ARCHIVED')),
    version    INTEGER      NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, code)
);
-- The "exactly one active primary" invariant — a second ACTIVE PRIMARY for
-- the same entity raises a unique-violation (mapped to RETRYABLE_CONFLICT).
CREATE UNIQUE INDEX IF NOT EXISTS books_one_active_primary
    ON books (entity_id) WHERE kind = 'PRIMARY' AND lifecycle = 'ACTIVE';

ALTER TABLE legal_entity_profile
    ADD CONSTRAINT legal_entity_profile_primary_book_fk
    FOREIGN KEY (primary_book_id) REFERENCES books(id);

-- ---------------------------------------------------------------------------
-- book_calendar_guard: one row per book — the serialization point for all
-- calendar mutations and book activation (§5.4).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS book_calendar_guard (
    book_id    UUID PRIMARY KEY REFERENCES books(id),
    revision   BIGINT       NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ  NOT NULL DEFAULT NOW()
);

-- ---------------------------------------------------------------------------
-- fiscal_years: identity container; periods carry the real date ranges.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS fiscal_years (
    id         UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    book_id    UUID        NOT NULL REFERENCES books(id),
    code       VARCHAR(16) NOT NULL,
    start_date DATE        NOT NULL,
    end_date   DATE        NOT NULL CHECK (end_date > start_date),
    version    INTEGER     NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (book_id, code)
);

-- ---------------------------------------------------------------------------
-- fiscal_periods: half-open [start_date, end_date), state machine
-- OPEN→SOFT_CLOSED→CLOSED→LOCKED (+ privileged CLOSED→OPEN reopen).
-- Non-overlap per book is serialized on book_calendar_guard (service layer).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS fiscal_periods (
    id                  UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    fiscal_year_id      UUID        NOT NULL REFERENCES fiscal_years(id),
    book_id             UUID        NOT NULL REFERENCES books(id),
    seq                 INTEGER     NOT NULL,
    name                VARCHAR(64) NOT NULL,
    start_date          DATE        NOT NULL,
    end_date            DATE        NOT NULL CHECK (end_date > start_date),
    state               VARCHAR(16) NOT NULL DEFAULT 'OPEN'
                        CHECK (state IN ('OPEN','SOFT_CLOSED','CLOSED','LOCKED')),
    closed_by_operation UUID        NULL,
    open_operation_id   UUID        NULL,
    reopen_reason       TEXT        NULL,
    version             INTEGER     NOT NULL DEFAULT 1,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (book_id, seq)
);
CREATE INDEX IF NOT EXISTS fiscal_periods_covering
    ON fiscal_periods (book_id, start_date, end_date);

-- ---------------------------------------------------------------------------
-- dimensions: definitions → values → content-addressed sets.
-- dimension_values carries denormalized entity_id so the composite FK
-- (entity_id, dimension_id) → dimension_definitions(entity_id, id) pins a
-- value to the same-entity dimension row.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS dimension_definitions (
    id         UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    entity_id  UUID         NOT NULL REFERENCES legal_entity_profile(entity_id),
    code       VARCHAR(64)  NOT NULL,
    name       VARCHAR(255) NOT NULL,
    version    INTEGER      NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, code),
    UNIQUE (entity_id, id)
);

CREATE TABLE IF NOT EXISTS dimension_values (
    id            UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    entity_id     UUID         NOT NULL,
    dimension_id  UUID         NOT NULL,
    code          VARCHAR(64)  NOT NULL,
    label         VARCHAR(255) NOT NULL,
    version       INTEGER      NOT NULL DEFAULT 1,
    created_at    TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    updated_at    TIMESTAMPTZ  NOT NULL DEFAULT NOW(),
    UNIQUE (dimension_id, code),
    UNIQUE (dimension_id, id),
    FOREIGN KEY (entity_id, dimension_id)
        REFERENCES dimension_definitions (entity_id, id)
);

CREATE TABLE IF NOT EXISTS dimension_sets (
    id           UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
    entity_id    UUID        NOT NULL REFERENCES legal_entity_profile(entity_id),
    digest       CHAR(64)    NOT NULL,
    member_count INTEGER     NOT NULL,
    version      INTEGER     NOT NULL DEFAULT 1,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, digest)
);

CREATE TABLE IF NOT EXISTS dimension_set_members (
    set_id         UUID        NOT NULL REFERENCES dimension_sets(id),
    dimension_id   UUID        NOT NULL,
    value_id       UUID        NOT NULL,
    dimension_code VARCHAR(64) NOT NULL,
    value_code     VARCHAR(64) NOT NULL,
    label_snapshot VARCHAR(255) NOT NULL,
    PRIMARY KEY (set_id, dimension_id),
    FOREIGN KEY (dimension_id, value_id)
        REFERENCES dimension_values (dimension_id, id)
);
CREATE INDEX IF NOT EXISTS dimension_set_members_value
    ON dimension_set_members (value_id);
