-- What an expense claim's line bought, and a person's own answer on the credit
-- of its tax: the facts a bill line has (spec expense-credit, requirement 6).
-- Every line so far states none.
ALTER TABLE expense_claim_lines
    ADD COLUMN IF NOT EXISTS catalog_item_id UUID REFERENCES catalog_items (catalog_item_id),
    ADD COLUMN IF NOT EXISTS hsn_sac VARCHAR(8),
    ADD COLUMN IF NOT EXISTS itc_outcome VARCHAR(12),
    ADD COLUMN IF NOT EXISTS itc_reason TEXT;
ALTER TABLE expense_claim_lines DROP CONSTRAINT IF EXISTS expense_claim_lines_purchase;
ALTER TABLE expense_claim_lines ADD CONSTRAINT expense_claim_lines_purchase CHECK (
    (catalog_item_id IS NULL OR hsn_sac IS NULL)
    AND (hsn_sac IS NULL OR hsn_sac ~ '^[0-9]{4,8}$')
    AND (itc_outcome IS NULL
         OR (itc_outcome IN ('ELIGIBLE', 'INELIGIBLE')
             AND itc_reason IS NOT NULL AND tax_code IS NOT NULL))
);
