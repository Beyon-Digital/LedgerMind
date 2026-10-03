-- =====================================================================
-- finance::inventory (O03) — tenant schema
-- =====================================================================
-- Inventory quantities, reservations, and weighted-average costing
-- (handoff §13.3, §25 O03).
--
--   * Multi-warehouse identity from day one: warehouses hold locations,
--     every balance/movement is keyed (entity, item, warehouse, location)
--     — one warehouse/location may be active initially, the grain is not.
--   * Weighted-average costing ONLY: `inv_costing_policies.method` is a
--     CHECK-constrained single-value vocabulary ('WEIGHTED_AVERAGE');
--     there is no FIFO/LIFO/standard-cost path anywhere in the lane.
--   * `inv_stock_balances` carries exact non-negative physical/reserved
--     quantities and the running weighted-average value (NUMERIC(28,8)
--     quantities, NUMERIC(28,4) value — the locked precision contract).
--   * `inv_stock_movements` is the append-only event spine: every fold
--     into the valuation layer is a row carrying qty/value deltas, the
--     post-fold layer state, the bound journal, and full lineage
--     (reservation, transfer, source document/line, source movement).
--   * `inv_valuation_layers` is the named valuation-layer model — one
--     row per movement = the weighted-average layer state after that
--     fold, for lineage and deterministic replay.
--   * `inv_reservations` earmark available stock (`available =
--     qty_physical - qty_reserved`); `inv_transfers` carry in-transit
--     quantity/value between warehouses so a dispatch+receive preserves
--     the group totals exactly.
--
-- VARCHAR+CHECK column vocab, SAME named guard functions (same body,
-- same trigger wiring) as the sibling lanes: append-only journals,
-- write-once origin facts, lane-driven columns, lifecycle whitelists,
-- forward-only versions.
-- =====================================================================

-- ---------------------------------------------------------------------
-- Master data — items carry their own UOM, stock policy, and the three
-- ledger accounts the lane posts against (inventory asset, COGS, and
-- the stock-adjustment offset).
-- ---------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS inv_items (
    item_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    sku VARCHAR(64) NOT NULL,
    name VARCHAR(200) NOT NULL,
    base_uom VARCHAR(16) NOT NULL,
    stock_policy VARCHAR(24) NOT NULL
        CHECK (stock_policy IN ('NON_NEGATIVE')),
    inventory_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    cogs_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    adjustment_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    lifecycle VARCHAR(12) NOT NULL DEFAULT 'ACTIVE'
        CHECK (lifecycle IN ('ACTIVE','INACTIVE')),
    created_command_id UUID NOT NULL,
    row_version BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, sku)
);

-- Alternate units of measure per item — `per_base` converts one alt UOM
-- into the item's base UOM (the unit every stock figure is recorded in).
CREATE TABLE IF NOT EXISTS inv_item_uom_conversions (
    item_id UUID NOT NULL REFERENCES inv_items (item_id),
    uom VARCHAR(16) NOT NULL,
    per_base NUMERIC(28,8) NOT NULL CHECK (per_base > 0),
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (item_id, uom)
);

CREATE TABLE IF NOT EXISTS inv_warehouses (
    warehouse_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    code VARCHAR(32) NOT NULL,
    name VARCHAR(200) NOT NULL,
    lifecycle VARCHAR(12) NOT NULL DEFAULT 'ACTIVE'
        CHECK (lifecycle IN ('ACTIVE','INACTIVE')),
    created_command_id UUID NOT NULL,
    row_version BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, code)
);

CREATE TABLE IF NOT EXISTS inv_locations (
    location_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    warehouse_id UUID NOT NULL REFERENCES inv_warehouses (warehouse_id),
    code VARCHAR(32) NOT NULL,
    is_default BOOLEAN NOT NULL DEFAULT FALSE,
    lifecycle VARCHAR(12) NOT NULL DEFAULT 'ACTIVE'
        CHECK (lifecycle IN ('ACTIVE','INACTIVE')),
    created_command_id UUID NOT NULL,
    row_version BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (warehouse_id, code)
);

-- One default location per warehouse (balance/movement grain resolves
-- through it when callers name only a warehouse).
CREATE UNIQUE INDEX IF NOT EXISTS inv_locations_one_default
    ON inv_locations (warehouse_id) WHERE is_default;

-- ---------------------------------------------------------------------
-- Costing policy — the versioned declaration that this entity+book runs
-- weighted-average. `method` is a one-value CHECK vocabulary on purpose:
-- the lane implements weighted-average ONLY and the row names it.
-- ---------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS inv_costing_policies (
    policy_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID NOT NULL,
    method VARCHAR(24) NOT NULL CHECK (method IN ('WEIGHTED_AVERAGE')),
    version INTEGER NOT NULL CHECK (version > 0),
    is_active BOOLEAN NOT NULL DEFAULT TRUE,
    effective_from DATE NOT NULL,
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, book_id, version)
);

CREATE UNIQUE INDEX IF NOT EXISTS inv_costing_policies_one_active
    ON inv_costing_policies (entity_id, book_id) WHERE is_active;

-- ---------------------------------------------------------------------
-- Source documents — the external origin a movement/reservation binds
-- to (a goods receipt note, sale order, adjustment memo...). `header_id`
-- optionally pins a C01/C02 commercial document the same way the
-- payables lane binds its bills.
-- ---------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS inv_source_documents (
    source_document_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    kind VARCHAR(24) NOT NULL
        CHECK (kind IN ('PURCHASE_RECEIPT','SALE_ORDER','CUSTOMER_RETURN',
                        'VENDOR_RETURN','TRANSFER','ADJUSTMENT','MANUAL')),
    external_ref VARCHAR(128),
    party_id UUID,
    header_id UUID REFERENCES commercial_headers_v2 (header_id),
    lifecycle VARCHAR(12) NOT NULL DEFAULT 'ACTIVE'
        CHECK (lifecycle IN ('ACTIVE','ARCHIVED')),
    created_command_id UUID NOT NULL,
    row_version BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, kind, external_ref)
);

CREATE TABLE IF NOT EXISTS inv_source_document_lines (
    source_line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    source_document_id UUID NOT NULL
        REFERENCES inv_source_documents (source_document_id),
    ordinal INTEGER NOT NULL CHECK (ordinal > 0),
    item_id UUID NOT NULL REFERENCES inv_items (item_id),
    qty NUMERIC(28,8) NOT NULL CHECK (qty > 0),
    uom VARCHAR(16) NOT NULL,
    unit_cost NUMERIC(28,8),
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (source_document_id, ordinal)
);

-- ---------------------------------------------------------------------
-- Reservations — earmark physical stock for a demand so
-- `available = qty_physical - qty_reserved` never over-allocates.
-- ---------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS inv_reservations (
    reservation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    item_id UUID NOT NULL REFERENCES inv_items (item_id),
    warehouse_id UUID NOT NULL REFERENCES inv_warehouses (warehouse_id),
    location_id UUID NOT NULL REFERENCES inv_locations (location_id),
    source_document_id UUID REFERENCES inv_source_documents (source_document_id),
    qty_initial NUMERIC(28,8) NOT NULL CHECK (qty_initial > 0),
    qty_outstanding NUMERIC(28,8) NOT NULL
        CHECK (qty_outstanding >= 0),
    state VARCHAR(12) NOT NULL DEFAULT 'ACTIVE'
        CHECK (state IN ('ACTIVE','RELEASED','CONSUMED')),
    expires_on DATE,
    created_command_id UUID NOT NULL,
    closed_command_id UUID,
    row_version BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (qty_outstanding <= qty_initial)
);

CREATE INDEX IF NOT EXISTS inv_reservations_balance_idx
    ON inv_reservations (entity_id, item_id, warehouse_id, location_id, state);

CREATE TABLE IF NOT EXISTS inv_reservation_events (
    reservation_event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    reservation_id UUID NOT NULL REFERENCES inv_reservations (reservation_id),
    kind VARCHAR(12) NOT NULL CHECK (kind IN ('CREATED','RELEASED','CONSUMED')),
    qty NUMERIC(28,8) NOT NULL CHECK (qty > 0),
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ---------------------------------------------------------------------
-- Transfers — stock moving between warehouses stays in transit until a
-- receive folds it into the destination layer; the row preserves the
-- shipped quantity/value so the group (origin + in-transit +
-- destination) never gains or loses stock.
-- ---------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS inv_transfers (
    transfer_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    item_id UUID NOT NULL REFERENCES inv_items (item_id),
    from_warehouse_id UUID NOT NULL REFERENCES inv_warehouses (warehouse_id),
    from_location_id UUID NOT NULL REFERENCES inv_locations (location_id),
    to_warehouse_id UUID NOT NULL REFERENCES inv_warehouses (warehouse_id),
    to_location_id UUID NOT NULL REFERENCES inv_locations (location_id),
    source_document_id UUID REFERENCES inv_source_documents (source_document_id),
    qty_shipped NUMERIC(28,8) NOT NULL CHECK (qty_shipped > 0),
    qty_received NUMERIC(28,8) NOT NULL DEFAULT 0
        CHECK (qty_received >= 0),
    qty_returned NUMERIC(28,8) NOT NULL DEFAULT 0
        CHECK (qty_returned >= 0),
    value_shipped NUMERIC(28,4) NOT NULL CHECK (value_shipped >= 0),
    value_received NUMERIC(28,4) NOT NULL DEFAULT 0
        CHECK (value_received >= 0),
    unit_cost NUMERIC(28,8) NOT NULL CHECK (unit_cost >= 0),
    costing_policy_id UUID NOT NULL REFERENCES inv_costing_policies (policy_id),
    state VARCHAR(12) NOT NULL DEFAULT 'IN_TRANSIT'
        CHECK (state IN ('IN_TRANSIT','COMPLETED','CANCELLED')),
    dispatch_command_id UUID NOT NULL,
    dispatch_movement_id UUID,
    dispatch_date DATE NOT NULL,
    row_version BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (from_warehouse_id <> to_warehouse_id OR from_location_id <> to_location_id),
    CHECK (qty_received + qty_returned <= qty_shipped)
);

CREATE INDEX IF NOT EXISTS inv_transfers_origin_idx
    ON inv_transfers (entity_id, item_id, from_warehouse_id, state);

-- ---------------------------------------------------------------------
-- The stock balance resource — one row per (entity, item, warehouse,
-- location). `qty_reserved` is the sum earmarked by ACTIVE reservations;
-- `value`/`unit_cost` are the running weighted-average layer state.
-- ---------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS inv_stock_balances (
    entity_id UUID NOT NULL,
    item_id UUID NOT NULL REFERENCES inv_items (item_id),
    warehouse_id UUID NOT NULL REFERENCES inv_warehouses (warehouse_id),
    location_id UUID NOT NULL REFERENCES inv_locations (location_id),
    qty_physical NUMERIC(28,8) NOT NULL DEFAULT 0
        CHECK (qty_physical >= 0),
    qty_reserved NUMERIC(28,8) NOT NULL DEFAULT 0
        CHECK (qty_reserved >= 0),
    value NUMERIC(28,4) NOT NULL DEFAULT 0 CHECK (value >= 0),
    unit_cost NUMERIC(28,8) NOT NULL DEFAULT 0 CHECK (unit_cost >= 0),
    last_movement_seq BIGINT NOT NULL DEFAULT 0,
    row_version BIGINT NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, item_id, warehouse_id, location_id),
    CHECK (qty_reserved <= qty_physical)
);

-- ---------------------------------------------------------------------
-- The append-only movement spine. `seq` is the per-balance commit order
-- (the layer's fold sequence); `qty_after`/`value_after` are the layer
-- state this fold produced. Posting kinds bind `journal_id`; transfers
-- bind `transfer_id`; reservation-consuming issues bind
-- `reservation_id`; returns bind `source_movement_id`.
-- ---------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS inv_stock_movements (
    movement_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    item_id UUID NOT NULL REFERENCES inv_items (item_id),
    warehouse_id UUID NOT NULL REFERENCES inv_warehouses (warehouse_id),
    location_id UUID NOT NULL REFERENCES inv_locations (location_id),
    seq BIGINT NOT NULL CHECK (seq > 0),
    kind VARCHAR(16) NOT NULL
        CHECK (kind IN ('RECEIPT','RETURN_RECEIPT','ISSUE','RETURN_ISSUE',
                        'TRANSFER_OUT','TRANSFER_IN','ADJUST')),
    adjustment_kind VARCHAR(16)
        CHECK (adjustment_kind IN ('QTY','VALUE','QTY_AND_VALUE')),
    qty_delta NUMERIC(28,8) NOT NULL,
    value_delta NUMERIC(28,4) NOT NULL,
    unit_cost NUMERIC(28,8) NOT NULL CHECK (unit_cost >= 0),
    qty_after NUMERIC(28,8) NOT NULL CHECK (qty_after >= 0),
    value_after NUMERIC(28,4) NOT NULL CHECK (value_after >= 0),
    accounting_date DATE NOT NULL,
    book_id UUID,
    journal_id UUID REFERENCES book_journals (id),
    reservation_id UUID REFERENCES inv_reservations (reservation_id),
    transfer_id UUID REFERENCES inv_transfers (transfer_id)
        DEFERRABLE INITIALLY DEFERRED,
    source_movement_id UUID REFERENCES inv_stock_movements (movement_id),
    source_document_id UUID REFERENCES inv_source_documents (source_document_id),
    source_line_id UUID REFERENCES inv_source_document_lines (source_line_id),
    costing_policy_id UUID NOT NULL REFERENCES inv_costing_policies (policy_id),
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, item_id, warehouse_id, location_id, seq),
    CHECK ((kind <> 'ADJUST' AND adjustment_kind IS NULL)
           OR (kind = 'ADJUST' AND adjustment_kind IS NOT NULL))
);

CREATE INDEX IF NOT EXISTS inv_stock_movements_item_idx
    ON inv_stock_movements (entity_id, item_id, warehouse_id, kind);
CREATE INDEX IF NOT EXISTS inv_stock_movements_transfer_idx
    ON inv_stock_movements (transfer_id);
CREATE INDEX IF NOT EXISTS inv_stock_movements_reservation_idx
    ON inv_stock_movements (reservation_id);

-- The valuation-layer model: the weighted-average layer state after
-- each movement folds in (one row per movement — the lineage a replay
-- or revaluation walks).
CREATE TABLE IF NOT EXISTS inv_valuation_layers (
    layer_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    item_id UUID NOT NULL,
    warehouse_id UUID NOT NULL,
    location_id UUID NOT NULL,
    movement_id UUID NOT NULL UNIQUE REFERENCES inv_stock_movements (movement_id),
    seq BIGINT NOT NULL CHECK (seq > 0),
    costing_policy_id UUID NOT NULL REFERENCES inv_costing_policies (policy_id),
    qty_on_hand NUMERIC(28,8) NOT NULL CHECK (qty_on_hand >= 0),
    value_on_hand NUMERIC(28,4) NOT NULL CHECK (value_on_hand >= 0),
    unit_cost NUMERIC(28,8) NOT NULL CHECK (unit_cost >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, item_id, warehouse_id, location_id, seq)
);

-- =====================================================================
-- Guard triggers (named-guard convention from the sibling lanes):
-- append-only journals, write-once origin facts, lane-driven columns,
-- lifecycle whitelists, forward-only versions.
-- =====================================================================

-- Append-only enforcement for the movement spine, the valuation layer,
-- and reservation events.
CREATE OR REPLACE FUNCTION inv_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'inv journal tables are append-only';
END;
$$ LANGUAGE plpgsql;

-- Item guard: identity facts write-once (sku, base_uom, stock_policy);
-- lifecycle moves ACTIVE -> INACTIVE only; forward-only version.
CREATE OR REPLACE FUNCTION inv_item_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'inv_items row_version must advance by exactly 1';
    END IF;
    IF NEW.item_id <> OLD.item_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.sku <> OLD.sku
        OR NEW.base_uom <> OLD.base_uom
        OR NEW.stock_policy <> OLD.stock_policy
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'inv_items origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle
        AND NOT (OLD.lifecycle = 'ACTIVE' AND NEW.lifecycle = 'INACTIVE') THEN
        RAISE EXCEPTION 'inv_items lifecycle transition % -> % is not permitted',
            OLD.lifecycle, NEW.lifecycle;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS inv_items_guard ON inv_items;
CREATE TRIGGER inv_items_guard BEFORE UPDATE ON inv_items
    FOR EACH ROW EXECUTE FUNCTION inv_item_guard();

-- Warehouse/location guard: identity facts write-once; lifecycle
-- ACTIVE -> INACTIVE only; forward-only version.
CREATE OR REPLACE FUNCTION inv_warehouse_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'inv_warehouses row_version must advance by exactly 1';
    END IF;
    IF NEW.warehouse_id <> OLD.warehouse_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.code <> OLD.code
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'inv_warehouses origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle
        AND NOT (OLD.lifecycle = 'ACTIVE' AND NEW.lifecycle = 'INACTIVE') THEN
        RAISE EXCEPTION 'inv_warehouses lifecycle transition % -> % is not permitted',
            OLD.lifecycle, NEW.lifecycle;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS inv_warehouses_guard ON inv_warehouses;
CREATE TRIGGER inv_warehouses_guard BEFORE UPDATE ON inv_warehouses
    FOR EACH ROW EXECUTE FUNCTION inv_warehouse_guard();

CREATE OR REPLACE FUNCTION inv_location_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'inv_locations row_version must advance by exactly 1';
    END IF;
    IF NEW.location_id <> OLD.location_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.warehouse_id <> OLD.warehouse_id
        OR NEW.code <> OLD.code
        OR NEW.is_default <> OLD.is_default
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'inv_locations origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle
        AND NOT (OLD.lifecycle = 'ACTIVE' AND NEW.lifecycle = 'INACTIVE') THEN
        RAISE EXCEPTION 'inv_locations lifecycle transition % -> % is not permitted',
            OLD.lifecycle, NEW.lifecycle;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS inv_locations_guard ON inv_locations;
CREATE TRIGGER inv_locations_guard BEFORE UPDATE ON inv_locations
    FOR EACH ROW EXECUTE FUNCTION inv_location_guard();

-- Source document guard: registration facts write-once; lifecycle
-- ACTIVE -> ARCHIVED only; forward-only version.
CREATE OR REPLACE FUNCTION inv_source_document_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'inv_source_documents row_version must advance by exactly 1';
    END IF;
    IF NEW.source_document_id <> OLD.source_document_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.kind <> OLD.kind
        OR NEW.external_ref IS DISTINCT FROM OLD.external_ref
        OR NEW.party_id IS DISTINCT FROM OLD.party_id
        OR NEW.header_id IS DISTINCT FROM OLD.header_id
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'inv_source_documents origin facts are write-once';
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle
        AND NOT (OLD.lifecycle = 'ACTIVE' AND NEW.lifecycle = 'ARCHIVED') THEN
        RAISE EXCEPTION 'inv_source_documents lifecycle transition % -> % is not permitted',
            OLD.lifecycle, NEW.lifecycle;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS inv_source_documents_guard ON inv_source_documents;
CREATE TRIGGER inv_source_documents_guard BEFORE UPDATE ON inv_source_documents
    FOR EACH ROW EXECUTE FUNCTION inv_source_document_guard();

-- Balance guard: the balance resource's keys are write-once; the
-- movement sequence is strictly monotonic (every applied movement
-- advances it by exactly 1); forward-only version.
CREATE OR REPLACE FUNCTION inv_balance_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'inv_stock_balances row_version must advance by exactly 1';
    END IF;
    IF NEW.entity_id <> OLD.entity_id
        OR NEW.item_id <> OLD.item_id
        OR NEW.warehouse_id <> OLD.warehouse_id
        OR NEW.location_id <> OLD.location_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'inv_stock_balances identity is write-once';
    END IF;
    -- Movement folds advance the sequence by exactly 1; reservation
    -- updates (qty_reserved only, no fold) leave it unchanged.
    IF NEW.last_movement_seq < OLD.last_movement_seq THEN
        RAISE EXCEPTION 'inv_stock_balances last_movement_seq is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS inv_stock_balances_guard ON inv_stock_balances;
CREATE TRIGGER inv_stock_balances_guard BEFORE UPDATE ON inv_stock_balances
    FOR EACH ROW EXECUTE FUNCTION inv_balance_guard();

-- Reservation guard: origin facts write-once; qty_outstanding only
-- decreases through the lane's typed commands; ACTIVE -> RELEASED or
-- CONSUMED only; forward-only version.
CREATE OR REPLACE FUNCTION inv_reservation_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'inv_reservations row_version must advance by exactly 1';
    END IF;
    IF NEW.reservation_id <> OLD.reservation_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.item_id <> OLD.item_id
        OR NEW.warehouse_id <> OLD.warehouse_id
        OR NEW.location_id <> OLD.location_id
        OR NEW.source_document_id IS DISTINCT FROM OLD.source_document_id
        OR NEW.qty_initial <> OLD.qty_initial
        OR NEW.expires_on IS DISTINCT FROM OLD.expires_on
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'inv_reservations origin facts are write-once';
    END IF;
    IF NEW.qty_outstanding > OLD.qty_outstanding THEN
        RAISE EXCEPTION 'inv_reservations qty_outstanding only decreases';
    END IF;
    IF NEW.state <> OLD.state THEN
        IF NOT (
            (OLD.state = 'ACTIVE' AND NEW.state IN ('RELEASED','CONSUMED'))
        ) THEN
            RAISE EXCEPTION 'inv_reservations state transition % -> % is not permitted',
                OLD.state, NEW.state;
        END IF;
    END IF;
    IF NEW.state = 'ACTIVE' AND NEW.closed_command_id IS NOT NULL THEN
        RAISE EXCEPTION 'inv_reservations close stamps require a terminal state';
    END IF;
    IF NEW.state IN ('RELEASED','CONSUMED') AND NEW.qty_outstanding <> 0 THEN
        RAISE EXCEPTION 'inv_reservations terminal states drain qty_outstanding';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS inv_reservations_guard ON inv_reservations;
CREATE TRIGGER inv_reservations_guard BEFORE UPDATE ON inv_reservations
    FOR EACH ROW EXECUTE FUNCTION inv_reservation_guard();

-- Transfer guard: dispatch facts write-once; received/returned counts
-- are monotonic through the lane's typed commands; IN_TRANSIT ->
-- COMPLETED/CANCELLED only; forward-only version.
CREATE OR REPLACE FUNCTION inv_transfer_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'inv_transfers row_version must advance by exactly 1';
    END IF;
    IF NEW.transfer_id <> OLD.transfer_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.item_id <> OLD.item_id
        OR NEW.from_warehouse_id <> OLD.from_warehouse_id
        OR NEW.from_location_id <> OLD.from_location_id
        OR NEW.to_warehouse_id <> OLD.to_warehouse_id
        OR NEW.to_location_id <> OLD.to_location_id
        OR NEW.source_document_id IS DISTINCT FROM OLD.source_document_id
        OR NEW.qty_shipped <> OLD.qty_shipped
        OR NEW.value_shipped <> OLD.value_shipped
        OR NEW.unit_cost <> OLD.unit_cost
        OR NEW.costing_policy_id <> OLD.costing_policy_id
        OR NEW.dispatch_command_id <> OLD.dispatch_command_id
        OR NEW.dispatch_movement_id IS DISTINCT FROM OLD.dispatch_movement_id
        OR NEW.dispatch_date <> OLD.dispatch_date
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'inv_transfers dispatch facts are write-once';
    END IF;
    IF NEW.qty_received < OLD.qty_received
        OR NEW.qty_returned < OLD.qty_returned
        OR NEW.value_received < OLD.value_received THEN
        RAISE EXCEPTION 'inv_transfers receipt/return counters are monotonic';
    END IF;
    IF NEW.state <> OLD.state THEN
        IF NOT (
            (OLD.state = 'IN_TRANSIT' AND NEW.state IN ('COMPLETED','CANCELLED'))
        ) THEN
            RAISE EXCEPTION 'inv_transfers state transition % -> % is not permitted',
                OLD.state, NEW.state;
        END IF;
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS inv_transfers_guard ON inv_transfers;
CREATE TRIGGER inv_transfers_guard BEFORE UPDATE ON inv_transfers
    FOR EACH ROW EXECUTE FUNCTION inv_transfer_guard();

-- Append-only journals.
DROP TRIGGER IF EXISTS inv_movements_append ON inv_stock_movements;
CREATE TRIGGER inv_movements_append BEFORE UPDATE OR DELETE ON inv_stock_movements
    FOR EACH ROW EXECUTE FUNCTION inv_append_only();

DROP TRIGGER IF EXISTS inv_layers_append ON inv_valuation_layers;
CREATE TRIGGER inv_layers_append BEFORE UPDATE OR DELETE ON inv_valuation_layers
    FOR EACH ROW EXECUTE FUNCTION inv_append_only();

DROP TRIGGER IF EXISTS inv_reservation_events_append ON inv_reservation_events;
CREATE TRIGGER inv_reservation_events_append BEFORE UPDATE OR DELETE ON inv_reservation_events
    FOR EACH ROW EXECUTE FUNCTION inv_append_only();

DROP TRIGGER IF EXISTS inv_uom_append ON inv_item_uom_conversions;
CREATE TRIGGER inv_uom_append BEFORE UPDATE OR DELETE ON inv_item_uom_conversions
    FOR EACH ROW EXECUTE FUNCTION inv_append_only();

DROP TRIGGER IF EXISTS inv_source_lines_append ON inv_source_document_lines;
CREATE TRIGGER inv_source_lines_append BEFORE UPDATE OR DELETE ON inv_source_document_lines
    FOR EACH ROW EXECUTE FUNCTION inv_append_only();
