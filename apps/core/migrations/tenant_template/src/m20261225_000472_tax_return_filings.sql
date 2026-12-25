-- Returns a person recorded as filed (spec india-gst-returns, requirement 7).
-- The primary key allows one filing of a form for a period. `document_ids` are
-- the documents the filed version reported and `correction_ids` the cancelled
-- documents it accounted for: what a later return must not report again, and
-- what it still has to.
CREATE TABLE IF NOT EXISTS tax_return_filings (
    entity_id             UUID NOT NULL,
    registration_id       UUID NOT NULL,
    form                  VARCHAR(6) NOT NULL,
    period_start          VARCHAR(7) NOT NULL,
    period_months         SMALLINT NOT NULL,
    version               INTEGER NOT NULL,
    payload_digest        VARCHAR(64) NOT NULL,
    -- The portal's acknowledgment number. Its shape is checked, not its truth.
    arn                   VARCHAR(15) NOT NULL CHECK (arn ~ '^[0-9A-Z]{15}$'),
    filed_on              DATE NOT NULL,
    evidence_ids          UUID[] NOT NULL CHECK (cardinality(evidence_ids) BETWEEN 1 AND 10),
    gstr1_filed_elsewhere BOOLEAN NOT NULL DEFAULT FALSE,
    notes                 VARCHAR(1000) NOT NULL DEFAULT '',
    document_ids          UUID[] NOT NULL,
    correction_ids        UUID[] NOT NULL,
    filed_by              UUID NOT NULL,
    command_id            UUID NOT NULL UNIQUE,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, registration_id, form, period_start, period_months),
    FOREIGN KEY (entity_id, registration_id, form, period_start, period_months, version)
        REFERENCES tax_return_versions
            (entity_id, registration_id, form, period_start, period_months, version)
);
DROP TRIGGER IF EXISTS tax_return_filings_append_only ON tax_return_filings;
CREATE TRIGGER tax_return_filings_append_only
    BEFORE UPDATE OR DELETE ON tax_return_filings
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();
DROP TRIGGER IF EXISTS tax_return_filings_no_truncate ON tax_return_filings;
CREATE TRIGGER tax_return_filings_no_truncate
    BEFORE TRUNCATE ON tax_return_filings
    FOR EACH STATEMENT EXECUTE FUNCTION india_tax_append_only();
