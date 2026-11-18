-- One item master (roadmap Phase 4, spec party-item-data requirements 5.1, 5.2).
-- A catalog item (what a document line names) can carry its HSN or SAC code and
-- a tax category, and can be linked to the one stock item (`inv_items`) it is
-- tracked as. Additive and nullable: existing items, lines and stock are
-- untouched, and no posted line is rewritten.
ALTER TABLE catalog_items
    ADD COLUMN IF NOT EXISTS hsn_sac VARCHAR(8)
        CHECK (hsn_sac IS NULL OR hsn_sac ~ '^[0-9]{4}([0-9]{2}([0-9]{2})?)?$'),
    ADD COLUMN IF NOT EXISTS tax_category VARCHAR(31)
        CHECK (tax_category IS NULL OR tax_category ~ '^[a-z][a-z0-9_-]{0,30}$'),
    ADD COLUMN IF NOT EXISTS inv_item_id UUID REFERENCES inv_items (item_id);
-- A stock item belongs to at most one catalog item.
CREATE UNIQUE INDEX IF NOT EXISTS idx_catalog_items_inv_item
    ON catalog_items (inv_item_id) WHERE inv_item_id IS NOT NULL;
