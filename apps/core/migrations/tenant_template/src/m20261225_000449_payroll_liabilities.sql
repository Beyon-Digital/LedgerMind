-- What was paid over to each authority for each month's payroll (spec
-- payroll-india, requirement 8). What is due follows from the posted runs.

CREATE TABLE IF NOT EXISTS payroll_liability_payments (
    payment_id         UUID PRIMARY KEY,
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    authority          VARCHAR(4) NOT NULL CHECK (authority IN ('PF','ESI','PT','TDS')),
    period_month       DATE NOT NULL CHECK (EXTRACT(DAY FROM period_month) = 1),
    amount             NUMERIC(28,4) NOT NULL CHECK (amount > 0),
    paid_on            DATE NOT NULL,
    bank_account_id    UUID NOT NULL REFERENCES bank_accounts (bank_account_id),
    challan_reference  VARCHAR(64) NOT NULL DEFAULT '',
    journal_id         UUID NOT NULL REFERENCES book_journals (id),
    created_command_id UUID NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_payroll_liability_payments_month
    ON payroll_liability_payments (entity_id, authority, period_month);

CREATE TABLE IF NOT EXISTS payroll_liability_payment_reversals (
    payment_id          UUID PRIMARY KEY REFERENCES payroll_liability_payments (payment_id),
    reversed_on         DATE NOT NULL,
    reason              VARCHAR(500) NOT NULL,
    reversal_journal_id UUID NOT NULL REFERENCES book_journals (id),
    created_command_id  UUID NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

DO $$
DECLARE t TEXT;
BEGIN
    FOREACH t IN ARRAY ARRAY['payroll_liability_payments', 'payroll_liability_payment_reversals']
    LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS payroll_append_only ON %I', t);
        EXECUTE format('CREATE TRIGGER payroll_append_only BEFORE UPDATE OR DELETE ON %I '
            'FOR EACH ROW EXECUTE FUNCTION payroll_append_only()', t);
    END LOOP;
END
$$;
