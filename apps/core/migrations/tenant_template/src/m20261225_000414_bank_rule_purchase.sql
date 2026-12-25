-- What the money a bank rule files buys (spec expense-credit 2.2): an item or an
-- HSN or SAC code, for the line of the bill it makes. A person's own answer on
-- credit is never part of a rule. Existing rules state nothing, as before.
ALTER TABLE bank_rules
    ADD COLUMN IF NOT EXISTS catalog_item_id UUID REFERENCES catalog_items (catalog_item_id),
    ADD COLUMN IF NOT EXISTS hsn_sac VARCHAR(8);

ALTER TABLE bank_rules DROP CONSTRAINT IF EXISTS bank_rules_purchase_check;
ALTER TABLE bank_rules ADD CONSTRAINT bank_rules_purchase_check CHECK (
    (catalog_item_id IS NULL OR hsn_sac IS NULL)
    AND (hsn_sac IS NULL OR hsn_sac ~ '^([0-9]{4}|[0-9]{6}|[0-9]{8})$')
    AND ((catalog_item_id IS NULL AND hsn_sac IS NULL)
         OR (direction = 'OUT' AND party_id IS NOT NULL))
);
