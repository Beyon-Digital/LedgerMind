-- Payments of a filed GSTR-3B a person recorded (spec india-gst-returns,
-- requirement 8). A settlement is never changed: a REVERSAL row takes it back
-- and a new one may follow. `amounts` keeps the filed computation, what was
-- paid, and the credit carried to the next period.
CREATE TABLE IF NOT EXISTS tax_return_settlements (
    settlement_id          UUID PRIMARY KEY,
    entity_id              UUID NOT NULL,
    registration_id        UUID NOT NULL,
    -- Constant, so that the row can name the filing it pays.
    form                   VARCHAR(6) NOT NULL DEFAULT 'GSTR3B' CHECK (form = 'GSTR3B'),
    period_start           VARCHAR(7) NOT NULL,
    period_months          SMALLINT NOT NULL CHECK (period_months IN (1, 3)),
    kind                   VARCHAR(10) NOT NULL CHECK (kind IN ('SETTLEMENT', 'REVERSAL')),
    reverses_settlement_id UUID UNIQUE REFERENCES tax_return_settlements (settlement_id),
    payment_date           DATE NOT NULL,
    -- Empty when credit covered all of the tax and nothing was paid.
    cash_account_id        UUID REFERENCES chart_of_accounts (id),
    challans               JSONB NOT NULL CHECK (jsonb_typeof(challans) = 'array'),
    evidence_ids           UUID[] NOT NULL CHECK (cardinality(evidence_ids) BETWEEN 1 AND 10),
    amounts                JSONB NOT NULL CHECK (jsonb_typeof(amounts) = 'object'),
    difference_reason      VARCHAR(500) NOT NULL DEFAULT '',
    -- The credit was taken from the payable account, because the registration
    -- has no input-credit account.
    input_role_fallback    BOOLEAN NOT NULL,
    -- Empty when there was no tax, no credit used and nothing paid.
    journal_id             UUID,
    created_by             UUID NOT NULL,
    command_id             UUID NOT NULL UNIQUE,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((kind = 'REVERSAL') = (reverses_settlement_id IS NOT NULL)),
    FOREIGN KEY (entity_id, registration_id, form, period_start, period_months)
        REFERENCES tax_return_filings
            (entity_id, registration_id, form, period_start, period_months)
);
CREATE INDEX IF NOT EXISTS idx_tax_return_settlements_period
    ON tax_return_settlements (entity_id, registration_id, period_start);
DROP TRIGGER IF EXISTS tax_return_settlements_append_only ON tax_return_settlements;
CREATE TRIGGER tax_return_settlements_append_only
    BEFORE UPDATE OR DELETE ON tax_return_settlements
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();
DROP TRIGGER IF EXISTS tax_return_settlements_no_truncate ON tax_return_settlements;
CREATE TRIGGER tax_return_settlements_no_truncate
    BEFORE TRUNCATE ON tax_return_settlements
    FOR EACH STATEMENT EXECUTE FUNCTION india_tax_append_only();
