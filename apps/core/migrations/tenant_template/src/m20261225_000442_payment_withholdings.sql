-- Income tax withheld on a vendor advance, or by a customer on a receipt (spec
-- india-tax-depth, requirement 9). Insert-only: an advance's withholding is
-- used up, given back and reversed through the events below.
CREATE TABLE IF NOT EXISTS payment_withholdings (
    payment_withholding_id UUID PRIMARY KEY,
    entity_id              UUID NOT NULL,
    payment_id             UUID NOT NULL UNIQUE REFERENCES payment_records (payment_id),
    party_id               UUID NOT NULL REFERENCES parties (party_id),
    registration_id        UUID NOT NULL REFERENCES tenant_tax_registrations (id),
    pack_version           VARCHAR(31) NOT NULL,
    -- DEDUCT: we withheld and owe it. DEDUCTED_BY_CUSTOMER: they withheld and
    -- we may claim it.
    direction              VARCHAR(24) NOT NULL,
    section                VARCHAR(31) NOT NULL,
    accounting_date        DATE NOT NULL,
    financial_year         VARCHAR(7) NOT NULL,
    deductee_kind          VARCHAR(16),
    pan_status             VARCHAR(8),
    certificate_number     VARCHAR(40),
    rate                   VARCHAR(31),
    rate_source            VARCHAR(16),
    base                   NUMERIC(28,4) NOT NULL,
    amount                 NUMERIC(28,4) NOT NULL,
    account_number         VARCHAR(31) NOT NULL,
    -- The customer's own certificate or reference.
    certificate_ref        VARCHAR(63),
    journal_id             UUID NOT NULL,
    settlement_id          UUID NOT NULL,
    command_id             UUID NOT NULL,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (direction IN ('DEDUCT', 'DEDUCTED_BY_CUSTOMER')),
    CHECK (base >= 0),
    CHECK (amount > 0),
    CHECK ((direction = 'DEDUCT') = (rate IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_payment_withholdings_year
    ON payment_withholdings (entity_id, party_id, section, financial_year, accounting_date);
DROP TRIGGER IF EXISTS payment_withholdings_append_only ON payment_withholdings;
CREATE TRIGGER payment_withholdings_append_only
    BEFORE UPDATE OR DELETE ON payment_withholdings
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();

CREATE TABLE IF NOT EXISTS payment_withholding_events (
    event_id                UUID PRIMARY KEY,
    entity_id               UUID NOT NULL,
    payment_withholding_id  UUID NOT NULL
        REFERENCES payment_withholdings (payment_withholding_id),
    seq                     INTEGER NOT NULL,
    kind                    VARCHAR(8) NOT NULL,
    amount                  NUMERIC(28,4) NOT NULL,
    -- The part of the advance's base this event covers.
    base                    NUMERIC(28,4) NOT NULL,
    document_withholding_id UUID
        REFERENCES commercial_document_withholdings (withholding_id),
    releases_event_id       UUID UNIQUE REFERENCES payment_withholding_events (event_id),
    journal_id              UUID,
    command_id              UUID NOT NULL,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (payment_withholding_id, seq),
    UNIQUE (command_id, payment_withholding_id, kind),
    CHECK (seq > 0),
    CHECK (kind IN ('CONSUMED', 'RELEASED', 'REVERSED')),
    CHECK (amount > 0 AND base >= 0),
    CHECK ((kind = 'REVERSED') = (document_withholding_id IS NULL)),
    CHECK ((kind = 'RELEASED') = (releases_event_id IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_payment_withholding_events_document
    ON payment_withholding_events (document_withholding_id);
DROP TRIGGER IF EXISTS payment_withholding_events_append_only ON payment_withholding_events;
CREATE TRIGGER payment_withholding_events_append_only
    BEFORE UPDATE OR DELETE ON payment_withholding_events
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();

-- What a customer withheld settles part of what it owed.
DO $$
DECLARE
    con RECORD;
BEGIN
    FOR con IN
        SELECT conname FROM pg_constraint
        WHERE conrelid = 'ar_settlement_sources'::regclass
          AND contype = 'c'
          AND pg_get_constraintdef(oid) ILIKE '%VOID_ABSORB%'
    LOOP
        EXECUTE format('ALTER TABLE ar_settlement_sources DROP CONSTRAINT %I', con.conname);
    END LOOP;
END $$;
ALTER TABLE ar_settlement_sources
    ADD CONSTRAINT ar_settlement_sources_kind_v2
    CHECK (kind IN ('RECEIPT', 'CREDIT_NOTE', 'WRITE_OFF', 'VOID_ABSORB', 'WITHHOLDING'));
