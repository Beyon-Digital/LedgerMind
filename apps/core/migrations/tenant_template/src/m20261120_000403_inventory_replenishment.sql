-- Inventory and order turnaround, slice S10 (M4): reorder rules.
--
-- A reorder rule says, for one stock item in one warehouse, when to reorder
-- (the reorder point), how much to order at a time (the reorder quantity), how
-- long a vendor takes (the lead time in whole days) and, optionally, which
-- vendor to ask. It is configuration, not history: a person sets, changes and
-- clears it through `inventory.replenishment.set`, and the command receipt and
-- audit row keep the old values. The row therefore has no event table; a change
-- moves `row_version` by exactly 1 (a forward-only version guard) and clearing
-- the rule deletes the row.
--
-- Suggestions are derived on read from the rules, the stock spine and the
-- order lines (`inventory/reorder_suggestions`); nothing here is a projection.
--
-- Idempotent and compatible with PostgreSQL 11.

CREATE TABLE IF NOT EXISTS inv_replenishment_rules (
    entity_id UUID NOT NULL,
    item_id UUID NOT NULL REFERENCES inv_items (item_id),
    warehouse_id UUID NOT NULL REFERENCES inv_warehouses (warehouse_id),
    -- At or below this projected available quantity (in the item's base unit)
    -- the item is due for reorder.
    reorder_point NUMERIC(28,8) NOT NULL,
    -- Orders are placed in whole multiples of this quantity.
    reorder_qty NUMERIC(28,8) NOT NULL,
    lead_time_days INTEGER NOT NULL,
    preferred_vendor_party_id UUID REFERENCES parties (party_id),
    created_command_id UUID NOT NULL,
    updated_command_id UUID NOT NULL,
    row_version BIGINT NOT NULL DEFAULT 1,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, item_id, warehouse_id),
    CHECK (reorder_point >= 0),
    CHECK (reorder_qty > 0),
    CHECK (lead_time_days >= 0 AND lead_time_days <= 365),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_inv_replenishment_rules_warehouse
    ON inv_replenishment_rules (entity_id, warehouse_id);

-- Identity is write-once and the version moves forward by exactly one. Deleting
-- a row is how a rule is cleared, so there is no delete guard.
CREATE OR REPLACE FUNCTION inv_replenishment_rule_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'inv_replenishment_rules row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.item_id <> OLD.item_id
        OR NEW.warehouse_id <> OLD.warehouse_id
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'inv_replenishment_rules identity is write-once';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS inv_replenishment_rule_guard_trg ON inv_replenishment_rules;
CREATE TRIGGER inv_replenishment_rule_guard_trg
    BEFORE UPDATE ON inv_replenishment_rules
    FOR EACH ROW EXECUTE FUNCTION inv_replenishment_rule_guard();

-- The turnaround reads walk the movement spine by accounting date, and look up
-- the open order lines of one stock item: the purchase-order lines through their
-- catalog item and the sales-order lines through the frozen stock link.
CREATE INDEX IF NOT EXISTS idx_inv_stock_movements_entity_date
    ON inv_stock_movements (entity_id, accounting_date, kind);
CREATE INDEX IF NOT EXISTS idx_proc_po_lines_catalog_item
    ON proc_po_lines (entity_id, catalog_item_id) WHERE catalog_item_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_sales_order_lines_inv_item
    ON sales_order_lines (entity_id, inv_item_id) WHERE inv_item_id IS NOT NULL;
