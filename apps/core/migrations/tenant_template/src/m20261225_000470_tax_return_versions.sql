-- Prepared GST returns and the review decisions behind them (spec
-- india-gst-returns, requirements 4.1 to 4.9). A version is worked out from the
-- books and never changed; a review revision is the whole set of decisions of
-- one registration and period. The latest row of each is the current one.
CREATE TABLE IF NOT EXISTS tax_return_versions (
    entity_id         UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    registration_id   UUID NOT NULL REFERENCES tenant_tax_registrations (id),
    form              VARCHAR(6) NOT NULL CHECK (form IN ('GSTR1', 'GSTR3B')),
    period_start      VARCHAR(7) NOT NULL
        CHECK (period_start ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
    period_months     SMALLINT NOT NULL CHECK (period_months IN (1, 3)),
    version           INTEGER NOT NULL CHECK (version > 0),
    builder_version   INTEGER NOT NULL CHECK (builder_version > 0),
    -- SHA-256 of everything the version was worked out from.
    books_fingerprint VARCHAR(64) NOT NULL,
    payload           JSONB NOT NULL CHECK (jsonb_typeof(payload) = 'object'),
    payload_digest    VARCHAR(64) NOT NULL,
    pack_id           VARCHAR(63) NOT NULL,
    pack_version      VARCHAR(31) NOT NULL,
    preparer_kind     VARCHAR(10) NOT NULL CHECK (preparer_kind IN ('PERSON', 'AUTOMATION')),
    automation_id     UUID,
    created_by        UUID NOT NULL,
    command_id        UUID NOT NULL UNIQUE,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, registration_id, form, period_start, period_months, version),
    CHECK ((preparer_kind = 'AUTOMATION') = (automation_id IS NOT NULL))
);
CREATE TABLE IF NOT EXISTS tax_return_reviews (
    entity_id        UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    registration_id  UUID NOT NULL REFERENCES tenant_tax_registrations (id),
    period_start     VARCHAR(7) NOT NULL
        CHECK (period_start ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
    period_months    SMALLINT NOT NULL CHECK (period_months IN (1, 3)),
    version          INTEGER NOT NULL CHECK (version > 0),
    decisions        JSONB NOT NULL CHECK (jsonb_typeof(decisions) = 'object'),
    decisions_digest VARCHAR(64) NOT NULL,
    reviewer         UUID NOT NULL,
    command_id       UUID NOT NULL UNIQUE,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, registration_id, period_start, period_months, version)
);

DO $$
DECLARE
    tbl TEXT;
BEGIN
    FOREACH tbl IN ARRAY ARRAY['tax_return_versions', 'tax_return_reviews'] LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', tbl || '_append_only', tbl);
        EXECUTE format(
            'CREATE TRIGGER %I BEFORE UPDATE OR DELETE ON %I '
            'FOR EACH ROW EXECUTE FUNCTION india_tax_append_only()',
            tbl || '_append_only', tbl);
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', tbl || '_no_truncate', tbl);
        EXECUTE format(
            'CREATE TRIGGER %I BEFORE TRUNCATE ON %I '
            'FOR EACH STATEMENT EXECUTE FUNCTION india_tax_append_only()',
            tbl || '_no_truncate', tbl);
    END LOOP;
END $$;
