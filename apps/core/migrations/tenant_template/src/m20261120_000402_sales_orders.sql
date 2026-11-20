-- Inventory and order turnaround, slice S6 (M3): sales orders.
--
-- A sales order is a commitment to a customer. It posts nothing: stock leaves
-- and cost of goods sold posts only through deliveries (slice S7), and an
-- invoice is drafted from what was delivered. Six owned tables:
--
--   sales_orders          the order header: customer, warehouse, lifecycle
--   sales_order_lines     ordered terms plus the delivered, returned and
--                         cancelled counters
--   sales_order_events    append-only history of the order
--   sales_order_counters  the per-entity order number sequence
--   sales_deliveries      a delivery or a delivery return (append-only)
--   sales_delivery_lines  its lines, with the stock movement and journal of
--                         each stock line (append-only)
--
-- Conventions follow the procurement lane: VARCHAR + CHECK vocabularies,
-- idempotent statements, BEFORE UPDATE guard triggers that freeze origin facts,
-- whitelist lifecycle moves and advance row_version by exactly 1, and
-- append-only journals. Compatible with PostgreSQL 11.

-- ---------------------------------------------------------------------
-- sales_orders
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS sales_orders (
    sales_order_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    book_id UUID NOT NULL REFERENCES books (id),
    party_id UUID NOT NULL REFERENCES parties (party_id),
    -- Assigned at confirm; NULL while the order is a draft.
    order_number VARCHAR(63),
    -- The customer's own reference, optional.
    order_ref VARCHAR(127),
    order_ref_norm VARCHAR(127),
    order_date DATE NOT NULL,
    requested_date DATE,
    currency VARCHAR(3) NOT NULL,
    -- Where reserved stock is held; required when reserve_stock is set.
    warehouse_id UUID REFERENCES inv_warehouses (warehouse_id),
    lifecycle VARCHAR(20) NOT NULL DEFAULT 'DRAFT',
    reserve_stock BOOLEAN NOT NULL DEFAULT FALSE,
    ordered_total NUMERIC(28,4) NOT NULL,
    memo VARCHAR(1024),
    confirmed_command_id UUID,
    confirmed_at TIMESTAMPTZ,
    closed_command_id UUID,
    closed_at TIMESTAMPTZ,
    event_seq BIGINT NOT NULL DEFAULT 0,
    created_command_id UUID NOT NULL,
    created_by_kind VARCHAR(16) NOT NULL,
    created_by_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version BIGINT NOT NULL DEFAULT 1,
    CHECK (lifecycle IN ('DRAFT','CONFIRMED','PARTIALLY_DELIVERED','DELIVERED',
                         'CLOSED','CANCELLED')),
    CHECK (NOT reserve_stock OR warehouse_id IS NOT NULL),
    CHECK (ordered_total >= 0),
    CHECK (order_ref_norm IS NULL OR order_ref_norm = upper(trim(order_ref))),
    CHECK (order_ref_norm IS NULL OR length(order_ref_norm) > 0),
    -- A live order has a number; only a cancelled draft never got one.
    CHECK (lifecycle IN ('DRAFT','CANCELLED') OR order_number IS NOT NULL),
    CHECK (event_seq >= 0),
    CHECK (row_version > 0)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_sales_orders_number
    ON sales_orders (entity_id, order_number) WHERE order_number IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_sales_orders_ref
    ON sales_orders (entity_id, party_id, order_ref_norm) WHERE order_ref_norm IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_sales_orders_entity
    ON sales_orders (entity_id, lifecycle);
CREATE INDEX IF NOT EXISTS idx_sales_orders_party
    ON sales_orders (entity_id, party_id);

-- ---------------------------------------------------------------------
-- sales_order_lines
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS sales_order_lines (
    sales_line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    sales_order_id UUID NOT NULL REFERENCES sales_orders (sales_order_id),
    seq INTEGER NOT NULL,
    catalog_item_id UUID REFERENCES catalog_items (catalog_item_id),
    -- Resolved from the catalog item's stock link and frozen at confirm.
    inv_item_id UUID REFERENCES inv_items (item_id),
    description VARCHAR(512) NOT NULL,
    uom_code VARCHAR(32),
    ordered_qty NUMERIC(28,8) NOT NULL,
    -- Base units per line unit, frozen with inv_item_id at confirm.
    base_qty_per_uom NUMERIC(28,8),
    unit_price NUMERIC(28,8) NOT NULL,
    discount_percent NUMERIC(9,6) NOT NULL DEFAULT 0,
    tax_code VARCHAR(31),
    -- Quantity x price less the line discount, rounded to money.
    extended_amount NUMERIC(28,4) NOT NULL,
    delivered_qty NUMERIC(28,8) NOT NULL DEFAULT 0,
    returned_qty NUMERIC(28,8) NOT NULL DEFAULT 0,
    cancelled_qty NUMERIC(28,8) NOT NULL DEFAULT 0,
    reservation_id UUID REFERENCES inv_reservations (reservation_id),
    row_version BIGINT NOT NULL DEFAULT 1,
    UNIQUE (sales_order_id, seq),
    CHECK (seq > 0),
    CHECK (ordered_qty > 0),
    CHECK (unit_price >= 0),
    CHECK (discount_percent >= 0 AND discount_percent <= 100),
    CHECK (extended_amount >= 0),
    CHECK (base_qty_per_uom IS NULL OR base_qty_per_uom > 0),
    CHECK ((inv_item_id IS NULL) = (base_qty_per_uom IS NULL)),
    CHECK (reservation_id IS NULL OR inv_item_id IS NOT NULL),
    CHECK (delivered_qty >= 0 AND returned_qty >= 0 AND cancelled_qty >= 0),
    CHECK (returned_qty <= delivered_qty),
    CHECK (delivered_qty - returned_qty + cancelled_qty <= ordered_qty),
    CHECK (row_version > 0)
);
CREATE INDEX IF NOT EXISTS idx_sales_order_lines_order
    ON sales_order_lines (sales_order_id, seq);
CREATE INDEX IF NOT EXISTS idx_sales_order_lines_reservation
    ON sales_order_lines (reservation_id) WHERE reservation_id IS NOT NULL;

-- ---------------------------------------------------------------------
-- sales_order_events
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS sales_order_events (
    event_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    sales_order_id UUID NOT NULL REFERENCES sales_orders (sales_order_id),
    seq BIGINT NOT NULL,
    kind VARCHAR(24) NOT NULL,
    detail JSONB,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (sales_order_id, seq),
    CHECK (kind IN ('CREATED','UPDATED','CONFIRMED','DELIVERED','RETURNED',
                    'INVOICED','CANCELLED','CLOSED','RESERVATION_RELEASED')),
    CHECK (seq > 0)
);

-- ---------------------------------------------------------------------
-- sales_order_counters - the order number sequence, one row per entity
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS sales_order_counters (
    entity_id UUID PRIMARY KEY,
    last_number BIGINT NOT NULL DEFAULT 0,
    CHECK (last_number >= 0)
);

-- ---------------------------------------------------------------------
-- sales_deliveries / sales_delivery_lines (written by slice S7)
-- ---------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS sales_deliveries (
    delivery_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    source_kind VARCHAR(12) NOT NULL,
    sales_order_id UUID REFERENCES sales_orders (sales_order_id),
    header_id UUID REFERENCES commercial_headers_v2 (header_id),
    doc_kind VARCHAR(10) NOT NULL,
    returns_delivery_id UUID REFERENCES sales_deliveries (delivery_id),
    delivery_ref VARCHAR(127) NOT NULL,
    delivery_date DATE NOT NULL,
    warehouse_id UUID NOT NULL REFERENCES inv_warehouses (warehouse_id),
    book_id UUID NOT NULL,
    source_document_id UUID REFERENCES inv_source_documents (source_document_id),
    created_command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (source_kind IN ('SALES_ORDER','INVOICE')),
    CHECK (doc_kind IN ('DELIVERY','RETURN')),
    CHECK ((sales_order_id IS NULL) <> (header_id IS NULL)),
    CHECK ((source_kind = 'SALES_ORDER') = (sales_order_id IS NOT NULL)),
    CHECK ((doc_kind = 'RETURN') = (returns_delivery_id IS NOT NULL)),
    CHECK (length(trim(delivery_ref)) > 0)
);
CREATE INDEX IF NOT EXISTS idx_sales_deliveries_order
    ON sales_deliveries (entity_id, sales_order_id) WHERE sales_order_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_sales_deliveries_header
    ON sales_deliveries (entity_id, header_id) WHERE header_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_sales_deliveries_returns
    ON sales_deliveries (returns_delivery_id) WHERE returns_delivery_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS sales_delivery_lines (
    delivery_line_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL,
    delivery_id UUID NOT NULL REFERENCES sales_deliveries (delivery_id),
    seq INTEGER NOT NULL,
    sales_line_id UUID REFERENCES sales_order_lines (sales_line_id),
    document_line_id UUID REFERENCES commercial_lines_v2 (line_id),
    inv_item_id UUID REFERENCES inv_items (item_id),
    location_id UUID REFERENCES inv_locations (location_id),
    qty NUMERIC(28,8) NOT NULL,
    base_qty NUMERIC(28,8),
    -- The movement value of a stock line, at the cost it left with.
    value NUMERIC(28,4),
    movement_id UUID REFERENCES inv_stock_movements (movement_id),
    journal_id UUID,
    returns_delivery_line_id UUID REFERENCES sales_delivery_lines (delivery_line_id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (delivery_id, seq),
    CHECK (seq > 0),
    CHECK (qty > 0),
    CHECK (base_qty IS NULL OR base_qty > 0),
    CHECK (value IS NULL OR value >= 0),
    CHECK ((sales_line_id IS NULL) <> (document_line_id IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_sales_delivery_lines_line
    ON sales_delivery_lines (sales_line_id) WHERE sales_line_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_sales_delivery_lines_document_line
    ON sales_delivery_lines (document_line_id) WHERE document_line_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_sales_delivery_lines_returns
    ON sales_delivery_lines (returns_delivery_line_id) WHERE returns_delivery_line_id IS NOT NULL;

-- The invoice draft path finds an order line's invoice lines by this reference.
CREATE INDEX IF NOT EXISTS idx_commercial_lines_sales_ref
    ON commercial_lines_v2 (entity_id, source_line_ref)
    WHERE source_line_ref LIKE 'sales-line:%';

-- ---------------------------------------------------------------------
-- Guard triggers
-- ---------------------------------------------------------------------

CREATE OR REPLACE FUNCTION sales_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'sales journal tables are append-only';
END;
$$ LANGUAGE plpgsql;

-- Order header: identity facts are write-once; the commercial terms are frozen
-- once the order leaves DRAFT; the lifecycle moves along the declared edges
-- (CLOSED and CANCELLED are terminal); the order number is assigned once, at
-- confirm; confirm and close stamps are write-once.
CREATE OR REPLACE FUNCTION sales_order_guard() RETURNS trigger AS $$
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'sales_orders row_version must advance by exactly 1';
    END IF;
    IF NEW.sales_order_id <> OLD.sales_order_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.book_id <> OLD.book_id
        OR NEW.created_command_id <> OLD.created_command_id
        OR NEW.created_by_kind <> OLD.created_by_kind
        OR NEW.created_by_id <> OLD.created_by_id
        OR NEW.created_at <> OLD.created_at THEN
        RAISE EXCEPTION 'sales_orders origin facts are write-once';
    END IF;
    IF OLD.lifecycle <> 'DRAFT' THEN
        IF NEW.party_id <> OLD.party_id
            OR NEW.order_ref IS DISTINCT FROM OLD.order_ref
            OR NEW.order_ref_norm IS DISTINCT FROM OLD.order_ref_norm
            OR NEW.order_date <> OLD.order_date
            OR NEW.requested_date IS DISTINCT FROM OLD.requested_date
            OR NEW.currency <> OLD.currency
            OR NEW.warehouse_id IS DISTINCT FROM OLD.warehouse_id
            OR NEW.reserve_stock <> OLD.reserve_stock
            OR NEW.ordered_total <> OLD.ordered_total
            OR NEW.memo IS DISTINCT FROM OLD.memo THEN
            RAISE EXCEPTION 'sales_orders terms are frozen once the order is confirmed';
        END IF;
    END IF;
    IF NEW.lifecycle <> OLD.lifecycle THEN
        IF NOT (
            (OLD.lifecycle = 'DRAFT'               AND NEW.lifecycle IN ('CONFIRMED','CANCELLED'))
         OR (OLD.lifecycle = 'CONFIRMED'           AND NEW.lifecycle IN ('PARTIALLY_DELIVERED','DELIVERED','CANCELLED'))
         OR (OLD.lifecycle = 'PARTIALLY_DELIVERED' AND NEW.lifecycle IN ('CONFIRMED','DELIVERED','CLOSED'))
         OR (OLD.lifecycle = 'DELIVERED'           AND NEW.lifecycle IN ('CONFIRMED','PARTIALLY_DELIVERED','CLOSED'))
        ) THEN
            RAISE EXCEPTION 'sales_orders lifecycle transition % -> % is not permitted',
                OLD.lifecycle, NEW.lifecycle;
        END IF;
    END IF;
    IF OLD.order_number IS NOT NULL THEN
        IF NEW.order_number IS DISTINCT FROM OLD.order_number THEN
            RAISE EXCEPTION 'sales_orders order_number is write-once';
        END IF;
    ELSIF NEW.order_number IS NOT NULL THEN
        IF NOT (OLD.lifecycle = 'DRAFT' AND NEW.lifecycle = 'CONFIRMED') THEN
            RAISE EXCEPTION 'sales_orders order_number is assigned at confirm';
        END IF;
    END IF;
    IF OLD.confirmed_at IS NOT NULL THEN
        IF NEW.confirmed_at IS DISTINCT FROM OLD.confirmed_at
            OR NEW.confirmed_command_id IS DISTINCT FROM OLD.confirmed_command_id THEN
            RAISE EXCEPTION 'sales_orders confirm stamps are write-once';
        END IF;
    ELSIF NEW.confirmed_at IS NOT NULL THEN
        IF NOT (OLD.lifecycle = 'DRAFT' AND NEW.lifecycle = 'CONFIRMED') THEN
            RAISE EXCEPTION 'sales_orders confirm stamps are set at confirm';
        END IF;
    END IF;
    IF OLD.closed_at IS NOT NULL THEN
        IF NEW.closed_at IS DISTINCT FROM OLD.closed_at
            OR NEW.closed_command_id IS DISTINCT FROM OLD.closed_command_id THEN
            RAISE EXCEPTION 'sales_orders close stamps are write-once';
        END IF;
    ELSIF NEW.closed_at IS NOT NULL THEN
        IF NEW.lifecycle NOT IN ('CLOSED','CANCELLED') THEN
            RAISE EXCEPTION 'sales_orders close stamps require CLOSED or CANCELLED';
        END IF;
    END IF;
    IF NEW.event_seq < OLD.event_seq THEN
        RAISE EXCEPTION 'sales_orders event_seq is monotonic';
    END IF;
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS sales_orders_guard ON sales_orders;
CREATE TRIGGER sales_orders_guard BEFORE UPDATE ON sales_orders
    FOR EACH ROW EXECUTE PROCEDURE sales_order_guard();

-- Order line: the ordered terms are write-once (a draft is edited by replacing
-- its lines); the stock item, the unit factor and the reservation are set once,
-- while the order is still a draft (confirm); the counters only ever grow.
CREATE OR REPLACE FUNCTION sales_order_line_guard() RETURNS trigger AS $$
DECLARE
    header_lifecycle VARCHAR(20);
BEGIN
    IF OLD.row_version + 1 <> NEW.row_version THEN
        RAISE EXCEPTION 'sales_order_lines row_version must advance by exactly 1';
    END IF;
    IF NEW.sales_line_id <> OLD.sales_line_id
        OR NEW.entity_id <> OLD.entity_id
        OR NEW.sales_order_id <> OLD.sales_order_id
        OR NEW.seq <> OLD.seq
        OR NEW.catalog_item_id IS DISTINCT FROM OLD.catalog_item_id
        OR NEW.description <> OLD.description
        OR NEW.uom_code IS DISTINCT FROM OLD.uom_code
        OR NEW.ordered_qty <> OLD.ordered_qty
        OR NEW.unit_price <> OLD.unit_price
        OR NEW.discount_percent <> OLD.discount_percent
        OR NEW.tax_code IS DISTINCT FROM OLD.tax_code
        OR NEW.extended_amount <> OLD.extended_amount THEN
        RAISE EXCEPTION 'sales_order_lines ordered terms are write-once';
    END IF;
    IF NEW.inv_item_id IS DISTINCT FROM OLD.inv_item_id
        OR NEW.base_qty_per_uom IS DISTINCT FROM OLD.base_qty_per_uom
        OR NEW.reservation_id IS DISTINCT FROM OLD.reservation_id THEN
        IF OLD.inv_item_id IS NOT NULL
            AND (NEW.inv_item_id IS DISTINCT FROM OLD.inv_item_id
                 OR NEW.base_qty_per_uom IS DISTINCT FROM OLD.base_qty_per_uom) THEN
            RAISE EXCEPTION 'sales_order_lines stock link is frozen once resolved';
        END IF;
        IF OLD.reservation_id IS NOT NULL AND NEW.reservation_id IS DISTINCT FROM OLD.reservation_id THEN
            RAISE EXCEPTION 'sales_order_lines reservation is write-once';
        END IF;
        SELECT lifecycle INTO header_lifecycle FROM sales_orders
            WHERE sales_order_id = OLD.sales_order_id;
        IF header_lifecycle IS DISTINCT FROM 'DRAFT' THEN
            RAISE EXCEPTION 'sales_order_lines stock link and reservation are set at confirm';
        END IF;
    END IF;
    IF NEW.delivered_qty < OLD.delivered_qty
        OR NEW.returned_qty < OLD.returned_qty
        OR NEW.cancelled_qty < OLD.cancelled_qty THEN
        RAISE EXCEPTION 'sales_order_lines counters are monotonic (no decreases)';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS sales_order_lines_guard ON sales_order_lines;
CREATE TRIGGER sales_order_lines_guard BEFORE UPDATE ON sales_order_lines
    FOR EACH ROW EXECUTE PROCEDURE sales_order_line_guard();

-- Lines are added and removed only while the order is a draft.
CREATE OR REPLACE FUNCTION sales_order_line_draft_only() RETURNS trigger AS $$
DECLARE
    header_lifecycle VARCHAR(20);
BEGIN
    IF TG_OP = 'DELETE' THEN
        SELECT lifecycle INTO header_lifecycle FROM sales_orders
            WHERE sales_order_id = OLD.sales_order_id;
        IF header_lifecycle IS DISTINCT FROM 'DRAFT' THEN
            RAISE EXCEPTION 'sales_order_lines of a confirmed order cannot be removed';
        END IF;
        RETURN OLD;
    END IF;
    SELECT lifecycle INTO header_lifecycle FROM sales_orders
        WHERE sales_order_id = NEW.sales_order_id;
    IF header_lifecycle IS DISTINCT FROM 'DRAFT' THEN
        RAISE EXCEPTION 'sales_order_lines of a confirmed order cannot be added';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS sales_order_lines_draft_only ON sales_order_lines;
CREATE TRIGGER sales_order_lines_draft_only BEFORE INSERT OR DELETE ON sales_order_lines
    FOR EACH ROW EXECUTE PROCEDURE sales_order_line_draft_only();

-- The order number sequence only ever counts up by one.
CREATE OR REPLACE FUNCTION sales_order_counter_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.entity_id <> OLD.entity_id OR NEW.last_number <> OLD.last_number + 1 THEN
        RAISE EXCEPTION 'sales_order_counters advance by exactly 1';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS sales_order_counters_guard ON sales_order_counters;
CREATE TRIGGER sales_order_counters_guard BEFORE UPDATE ON sales_order_counters
    FOR EACH ROW EXECUTE PROCEDURE sales_order_counter_guard();

CREATE OR REPLACE FUNCTION sales_order_counter_no_delete() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'sales_order_counters rows are never deleted';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS sales_order_counters_no_delete ON sales_order_counters;
CREATE TRIGGER sales_order_counters_no_delete BEFORE DELETE ON sales_order_counters
    FOR EACH ROW EXECUTE PROCEDURE sales_order_counter_no_delete();

-- Append-only journals.
DROP TRIGGER IF EXISTS sales_order_events_append ON sales_order_events;
CREATE TRIGGER sales_order_events_append BEFORE UPDATE OR DELETE ON sales_order_events
    FOR EACH ROW EXECUTE PROCEDURE sales_append_only();

DROP TRIGGER IF EXISTS sales_deliveries_append ON sales_deliveries;
CREATE TRIGGER sales_deliveries_append BEFORE UPDATE OR DELETE ON sales_deliveries
    FOR EACH ROW EXECUTE PROCEDURE sales_append_only();

DROP TRIGGER IF EXISTS sales_delivery_lines_append ON sales_delivery_lines;
CREATE TRIGGER sales_delivery_lines_append BEFORE UPDATE OR DELETE ON sales_delivery_lines
    FOR EACH ROW EXECUTE PROCEDURE sales_append_only();
