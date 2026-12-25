-- What an Indian export and return need to know about an issued document, kept
-- as it was when the document issued (spec india-tax-depth, requirement 11).

-- The seller details of a GST registration, one revision per save.
CREATE TABLE IF NOT EXISTS tax_registration_details (
    detail_id           UUID PRIMARY KEY,
    registration_id     UUID NOT NULL REFERENCES tenant_tax_registrations (id),
    revision            INTEGER NOT NULL,
    legal_name          VARCHAR(100) NOT NULL,
    trade_name          VARCHAR(100),
    address1            VARCHAR(100) NOT NULL,
    address2            VARCHAR(100),
    place               VARCHAR(50) NOT NULL,
    pincode             VARCHAR(6) NOT NULL,
    state_code          VARCHAR(2) NOT NULL,
    phone               VARCHAR(12),
    email               VARCHAR(100),
    -- The workspace's own statement that e-invoicing applies to it.
    einvoice_applicable BOOLEAN NOT NULL DEFAULT FALSE,
    command_id          UUID NOT NULL UNIQUE,
    recorded_by_kind    VARCHAR(24) NOT NULL,
    recorded_by_id      UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (registration_id, revision),
    CHECK (revision > 0),
    CHECK (pincode ~ '^[1-9][0-9]{5}$'),
    CHECK (state_code ~ '^[0-9]{2}$')
);
DROP TRIGGER IF EXISTS tax_registration_details_append_only ON tax_registration_details;
CREATE TRIGGER tax_registration_details_append_only
    BEFORE UPDATE OR DELETE ON tax_registration_details
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();

-- The GST unit quantity code a unit of measure stands for (closed list in Rust).
ALTER TABLE units_of_measure
    ADD COLUMN IF NOT EXISTS gst_uqc VARCHAR(8);

-- One row per document issued under a GST registration, written once.
CREATE TABLE IF NOT EXISTS commercial_document_gst_facts (
    header_id              UUID PRIMARY KEY REFERENCES commercial_headers_v2 (header_id),
    entity_id              UUID NOT NULL,
    registration_id        UUID NOT NULL REFERENCES tenant_tax_registrations (id),
    -- The workspace's own GSTIN and details, whichever side it is on.
    seller_detail_id       UUID REFERENCES tax_registration_details (detail_id),
    seller_gstin           VARCHAR(15) NOT NULL,
    supply_type            VARCHAR(8) NOT NULL,
    -- A state code, 96 for a place outside India, null when nothing says.
    place_of_supply        VARCHAR(2),
    reverse_charge         BOOLEAN NOT NULL,
    document_title         VARCHAR(16) NOT NULL,
    counterparty_gstin     VARCHAR(15),
    counterparty_treatment VARCHAR(16),
    counterparty_snapshot  JSONB NOT NULL,
    line_facts             JSONB NOT NULL,
    einvoice_applicable    BOOLEAN NOT NULL,
    facts_version          VARCHAR(31) NOT NULL,
    command_id             UUID NOT NULL,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (supply_type IN ('B2B', 'B2C', 'SEZWP', 'SEZWOP', 'EXPWP', 'EXPWOP', 'DEXP')),
    CHECK (place_of_supply IS NULL OR place_of_supply ~ '^[0-9]{2}$'),
    CHECK (document_title IN ('TAX_INVOICE', 'BILL_OF_SUPPLY', 'CREDIT_NOTE', 'DEBIT_NOTE'))
);
CREATE INDEX IF NOT EXISTS idx_commercial_document_gst_facts_registration
    ON commercial_document_gst_facts (registration_id, header_id);
DROP TRIGGER IF EXISTS commercial_document_gst_facts_append_only ON commercial_document_gst_facts;
CREATE TRIGGER commercial_document_gst_facts_append_only
    BEFORE UPDATE OR DELETE ON commercial_document_gst_facts
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();
