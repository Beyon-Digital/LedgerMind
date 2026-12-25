-- A statement of account as it was prepared for a customer
-- (spec suite-docs-email-reports, 2.7): frozen, so its PDF and link never change.
CREATE TABLE IF NOT EXISTS customer_statements (
    statement_id    UUID PRIMARY KEY,
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    party_id        UUID NOT NULL REFERENCES parties (party_id),
    period_start    DATE NOT NULL,
    period_end      DATE NOT NULL,
    payload         JSONB NOT NULL,
    payload_digest  CHAR(64) NOT NULL,
    created_command_id UUID NOT NULL UNIQUE,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (period_end >= period_start),
    CHECK (jsonb_typeof(payload) = 'object')
);
CREATE INDEX IF NOT EXISTS idx_customer_statements_party
    ON customer_statements (entity_id, party_id, created_at DESC);

DROP TRIGGER IF EXISTS customer_statements_append_only ON customer_statements;
CREATE TRIGGER customer_statements_append_only BEFORE UPDATE OR DELETE ON customer_statements
    FOR EACH ROW EXECUTE FUNCTION documents_out_append_only();
DROP TRIGGER IF EXISTS customer_statements_no_truncate ON customer_statements;
CREATE TRIGGER customer_statements_no_truncate BEFORE TRUNCATE ON customer_statements
    FOR EACH STATEMENT EXECUTE FUNCTION documents_out_append_only();
