-- Reverse charge (india-tax-depth slice 4): who charged a frozen tax
-- component, and where a self-assessed component's input side was posted.
--
-- Every existing row is supplier-charged, which the default states; the
-- insert-only guard on the table is untouched.
ALTER TABLE commercial_line_taxes
    ADD COLUMN IF NOT EXISTS charge_basis VARCHAR(16) NOT NULL DEFAULT 'SUPPLIER'
        CHECK (charge_basis IN ('SUPPLIER', 'REVERSE_CHARGE')),
    ADD COLUMN IF NOT EXISTS offset_account_number VARCHAR(31) NULL;
