-- MT940 and CAMT.053 statement files (spec bank-statement-formats): the two
-- lists of accepted formats gain them. Every existing row stays valid.
ALTER TABLE bank_accounts DROP CONSTRAINT IF EXISTS bank_accounts_connector_check;
ALTER TABLE bank_accounts ADD CONSTRAINT bank_accounts_connector_check
    CHECK (connector IN ('CSV', 'OFX', 'QFX', 'MT940', 'CAMT053', 'MANUAL'));

ALTER TABLE bank_imports DROP CONSTRAINT IF EXISTS bank_imports_source_kind_check;
ALTER TABLE bank_imports ADD CONSTRAINT bank_imports_source_kind_check
    CHECK (source_kind IN ('CSV', 'OFX', 'QFX', 'MT940', 'CAMT053'));
