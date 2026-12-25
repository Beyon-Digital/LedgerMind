-- Income tax withheld on a bill, or collected on an invoice, when it issued
-- (spec india-tax-depth, requirements 8.4 and 10.1). One row for every document
-- that named a section, also when nothing was withheld, so the year's total can
-- be read from here alone. Never changed: voiding the document is the only
-- undo, and readers leave voided documents out.
CREATE TABLE IF NOT EXISTS commercial_document_withholdings (
    withholding_id      UUID PRIMARY KEY,
    entity_id           UUID NOT NULL,
    header_id           UUID NOT NULL UNIQUE REFERENCES commercial_headers_v2 (header_id),
    party_id            UUID NOT NULL REFERENCES parties (party_id),
    registration_id     UUID NOT NULL REFERENCES tenant_tax_registrations (id),
    pack_id             VARCHAR(63) NOT NULL,
    pack_version        VARCHAR(31) NOT NULL,
    section             VARCHAR(31) NOT NULL,
    direction           VARCHAR(8) NOT NULL,
    accounting_date     DATE NOT NULL,
    financial_year      VARCHAR(7) NOT NULL,
    deductee_kind       VARCHAR(16),
    pan_status          VARCHAR(8) NOT NULL,
    certificate_number  VARCHAR(40),
    rate                VARCHAR(31) NOT NULL,
    rate_source         VARCHAR(16) NOT NULL,
    base                NUMERIC(28,4) NOT NULL,
    catch_up_base       NUMERIC(28,4) NOT NULL DEFAULT 0,
    -- The part already withheld on advances for this supply.
    advance_offset      NUMERIC(28,4) NOT NULL DEFAULT 0,
    -- What this document's own leg posted: the withholding less the offset.
    amount              NUMERIC(28,4) NOT NULL,
    below_threshold     BOOLEAN NOT NULL,
    account_number      VARCHAR(31) NOT NULL,
    journal_id          UUID,
    settlement_id       UUID,
    command_id          UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (direction IN ('DEDUCT', 'COLLECT')),
    CHECK (deductee_kind IS NULL OR deductee_kind IN ('INDIVIDUAL_HUF', 'OTHER')),
    CHECK (pan_status IN ('VALID', 'MISSING')),
    CHECK (rate_source IN ('CERTIFICATE', 'NO_PAN', 'DEDUCTEE_KIND')),
    CHECK (base >= 0 AND catch_up_base >= 0 AND advance_offset >= 0 AND amount >= 0),
    CHECK (NOT below_threshold OR (amount = 0 AND advance_offset = 0)),
    CHECK ((amount = 0) = (journal_id IS NULL)),
    CHECK (direction = 'COLLECT' OR (amount = 0) = (settlement_id IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_commercial_document_withholdings_year
    ON commercial_document_withholdings
       (entity_id, party_id, section, financial_year, accounting_date);
DROP TRIGGER IF EXISTS commercial_document_withholdings_append_only
    ON commercial_document_withholdings;
CREATE TRIGGER commercial_document_withholdings_append_only
    BEFORE UPDATE OR DELETE ON commercial_document_withholdings
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();

-- The tax a bill withholds settles part of what the supplier is owed.
DO $$
DECLARE
    con RECORD;
BEGIN
    FOR con IN
        SELECT conname FROM pg_constraint
        WHERE conrelid = 'ap_settlement_sources'::regclass
          AND contype = 'c'
          AND pg_get_constraintdef(oid) ILIKE '%VOID_ABSORB%'
    LOOP
        EXECUTE format('ALTER TABLE ap_settlement_sources DROP CONSTRAINT %I', con.conname);
    END LOOP;
END $$;
ALTER TABLE ap_settlement_sources
    ADD CONSTRAINT ap_settlement_sources_kind_v2
    CHECK (kind IN ('PAYMENT', 'DEBIT_NOTE', 'WRITE_OFF', 'VOID_ABSORB', 'WITHHOLDING'));
