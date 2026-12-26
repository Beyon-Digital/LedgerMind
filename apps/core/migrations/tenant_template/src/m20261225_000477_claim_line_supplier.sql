-- The supplier's own invoice behind an expense claim's line, all of it or none:
-- without it the line's tax cannot be found in GSTR-2B (spec expense-credit,
-- requirement 7). Every line so far states none.
ALTER TABLE expense_claim_lines
    ADD COLUMN IF NOT EXISTS supplier_gstin CHAR(15),
    ADD COLUMN IF NOT EXISTS supplier_invoice_number VARCHAR(100),
    ADD COLUMN IF NOT EXISTS supplier_invoice_date DATE;
ALTER TABLE expense_claim_lines DROP CONSTRAINT IF EXISTS expense_claim_lines_supplier;
ALTER TABLE expense_claim_lines ADD CONSTRAINT expense_claim_lines_supplier CHECK (
    num_nulls(supplier_gstin, supplier_invoice_number, supplier_invoice_date) IN (0, 3)
    AND (supplier_invoice_number IS NULL OR btrim(supplier_invoice_number) <> '')
);
