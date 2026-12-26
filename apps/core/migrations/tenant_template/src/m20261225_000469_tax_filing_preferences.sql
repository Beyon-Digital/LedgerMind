-- How often a GST registration files its returns, from a month onward (spec
-- india-gst-returns, requirement 1.1). One row per save; the row with the
-- highest version that has started by a month decides that month. No row means
-- monthly.
CREATE TABLE IF NOT EXISTS tax_filing_preferences (
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    registration_id UUID NOT NULL REFERENCES tenant_tax_registrations (id),
    version         INTEGER NOT NULL CHECK (version > 0),
    frequency       VARCHAR(9) NOT NULL CHECK (frequency IN ('MONTHLY', 'QUARTERLY')),
    effective_from  VARCHAR(7) NOT NULL
        CHECK (effective_from ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
    created_by      UUID NOT NULL,
    command_id      UUID NOT NULL UNIQUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, registration_id, version),
    CHECK (frequency = 'MONTHLY' OR substr(effective_from, 6, 2) IN ('01', '04', '07', '10'))
);
DROP TRIGGER IF EXISTS tax_filing_preferences_append_only ON tax_filing_preferences;
CREATE TRIGGER tax_filing_preferences_append_only
    BEFORE UPDATE OR DELETE ON tax_filing_preferences
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();
DROP TRIGGER IF EXISTS tax_filing_preferences_no_truncate ON tax_filing_preferences;
CREATE TRIGGER tax_filing_preferences_no_truncate
    BEFORE TRUNCATE ON tax_filing_preferences
    FOR EACH STATEMENT EXECUTE FUNCTION india_tax_append_only();
