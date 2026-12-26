-- Which part of the cash-flow statement a balance-sheet account belongs to
-- (spec suite-docs-email-reports 9.4). Each choice is a new row; the latest for
-- a book and account is in force, and an account without one follows the
-- defaults in `finance/reporting/cash_flow.rs`.
CREATE TABLE IF NOT EXISTS cash_flow_account_classes (
    seq             BIGSERIAL PRIMARY KEY,
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    book_id         UUID NOT NULL REFERENCES books (id),
    account_id      UUID NOT NULL REFERENCES chart_of_accounts (id),
    cash_class      VARCHAR(16) NOT NULL,
    command_id      UUID NOT NULL,
    set_by_kind     VARCHAR(24) NOT NULL,
    set_by_id       UUID NOT NULL,
    set_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (cash_class IN ('CASH', 'OPERATING', 'INVESTING', 'FINANCING'))
);
CREATE INDEX IF NOT EXISTS idx_cash_flow_account_classes_latest
    ON cash_flow_account_classes (book_id, account_id, seq DESC);

CREATE OR REPLACE FUNCTION finance_reporting_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS cash_flow_account_classes_append_only ON cash_flow_account_classes;
CREATE TRIGGER cash_flow_account_classes_append_only
    BEFORE UPDATE OR DELETE ON cash_flow_account_classes
    FOR EACH ROW EXECUTE FUNCTION finance_reporting_append_only();
DROP TRIGGER IF EXISTS cash_flow_account_classes_no_truncate ON cash_flow_account_classes;
CREATE TRIGGER cash_flow_account_classes_no_truncate
    BEFORE TRUNCATE ON cash_flow_account_classes
    FOR EACH STATEMENT EXECUTE FUNCTION finance_reporting_append_only();
