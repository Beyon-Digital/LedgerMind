-- GSTR-2B statements a person imported (spec india-gst-returns, requirement 3).
-- One version per file for a registration and month; every amount inside
-- `parsed` is the file's own decimal text. The file itself is the evidence
-- object.
CREATE TABLE IF NOT EXISTS gstr2b_statements (
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    registration_id    UUID NOT NULL REFERENCES tenant_tax_registrations (id),
    period             VARCHAR(7) NOT NULL
        CHECK (period ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
    version            INTEGER NOT NULL CHECK (version > 0),
    evidence_id        UUID NOT NULL REFERENCES evidence_objects (evidence_id),
    raw_sha256         VARCHAR(64) NOT NULL,
    -- The published format the file was read with.
    schema_version     VARCHAR(31) NOT NULL,
    parsed             JSONB NOT NULL CHECK (jsonb_typeof(parsed) = 'object'),
    parsed_digest      VARCHAR(64) NOT NULL,
    complete           BOOLEAN NOT NULL,
    unsupported_tables JSONB NOT NULL CHECK (jsonb_typeof(unsupported_tables) = 'array'),
    row_count          INTEGER NOT NULL CHECK (row_count BETWEEN 0 AND 20000),
    created_by         UUID NOT NULL,
    command_id         UUID NOT NULL UNIQUE,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, registration_id, period, version)
);
DROP TRIGGER IF EXISTS gstr2b_statements_append_only ON gstr2b_statements;
CREATE TRIGGER gstr2b_statements_append_only
    BEFORE UPDATE OR DELETE ON gstr2b_statements
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();
DROP TRIGGER IF EXISTS gstr2b_statements_no_truncate ON gstr2b_statements;
CREATE TRIGGER gstr2b_statements_no_truncate
    BEFORE TRUNCATE ON gstr2b_statements
    FOR EACH STATEMENT EXECUTE FUNCTION india_tax_append_only();
