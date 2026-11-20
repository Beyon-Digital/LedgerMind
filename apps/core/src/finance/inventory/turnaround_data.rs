//! The reads behind turnaround (requirements 6.2 to 6.4): what each reorder rule
//! sees, the figures for a date range, the age of the stock on hand and the
//! cycle times of orders and purchases.
//!
//! Every figure is computed on read, in one transaction, from the append-only
//! movement spine (`inv_stock_movements`, which a manual journal cannot move),
//! the stock balances, the order tables and the order events, then handed to the
//! pure arithmetic in `turnaround.rs`. Nothing is stored. Every statement is
//! scoped to the caller's entity, so another entity's rows never appear.

use std::collections::HashMap;
use std::str::FromStr;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::error::InventoryError;
use super::rowutil as ru;
use super::turnaround::{self, TurnaroundError};

/// The longest date range a figure is computed for (ten years).
pub const MAX_RANGE_DAYS: i64 = 3660;
/// The most completed lines a cycle read will take in one range. More than this
/// is refused (`range_too_large`) rather than answered from a part of them.
pub const MAX_CYCLE_ROWS: i64 = 20_000;

fn map_arith(e: TurnaroundError) -> InventoryError {
    match e {
        TurnaroundError::InvalidRule => InventoryError::forbidden(e.reason()),
        _ => InventoryError::dependency(e.reason()),
    }
}

fn decimal(raw: String, col: &str) -> Result<Decimal, InventoryError> {
    Decimal::from_str(raw.trim()).map_err(|_| InventoryError::dependency(format!("{col}_decode")))
}

fn dec_col(row: &sea_orm::QueryResult, col: &str) -> Result<Decimal, InventoryError> {
    decimal(ru::req_str(row, col)?, col)
}

fn opt_dec_col(row: &sea_orm::QueryResult, col: &str) -> Result<Option<Decimal>, InventoryError> {
    ru::opt_str(row, col)?.map(|v| decimal(v, col)).transpose()
}

fn date_col(row: &sea_orm::QueryResult, col: &str) -> Result<NaiveDate, InventoryError> {
    ru::req_str(row, col)?
        .parse()
        .map_err(|_| InventoryError::dependency(format!("{col}_decode")))
}

fn opt_text(v: Option<String>) -> sea_orm::Value {
    sea_orm::Value::String(v.map(Box::new))
}

fn opt_uuid_text(v: Option<&Uuid>) -> sea_orm::Value {
    opt_text(v.map(|u| u.to_string()))
}

/// A quantity as plain decimal text with no trailing zeros ("10", "5.5").
pub fn qty_text(value: &Decimal) -> String {
    value.normalize().to_string()
}

// ---------------------------------------------------------------------------
// SQL
// ---------------------------------------------------------------------------

/// Every reorder rule of the entity (optionally of one warehouse or item) whose
/// item and warehouse are still active (neither can take stock otherwise, so a
/// rule there would ask for a reorder forever) with what it needs to be judged:
/// physical and reserved stock of the warehouse, the quantity still to arrive
/// on purchase orders (submitted, approved or part received, converted to the
/// base unit; lines whose unit cannot be converted are named, not guessed), the
/// sales demand that holds no reservation, and the price on the most recent
/// purchase order line a person approved for the preferred vendor. On-order
/// stock is counted against every warehouse that has a rule for the item, and an
/// order with no warehouse counts against every warehouse that has a rule: a
/// purchase order does not name a warehouse.
pub const Q_REORDER_RULES: &str = r#"
SELECT r.item_id::text AS item_id, i.sku, i.name AS item_name, i.base_uom AS uom,
       r.warehouse_id::text AS warehouse_id, w.code AS warehouse_code, w.name AS warehouse_name,
       r.reorder_point::text AS reorder_point, r.reorder_qty::text AS reorder_qty,
       r.lead_time_days::text AS lead_time_days, r.row_version::text AS row_version,
       r.preferred_vendor_party_id::text AS preferred_vendor_party_id,
       v.display_name AS vendor_name,
       COALESCE(st.physical, 0)::text AS physical,
       COALESCE(st.reserved, 0)::text AS reserved,
       oo.on_order::text AS on_order,
       oo.unconvertible_units,
       dm.open_demand::text AS open_demand,
       pr.unit_price::text AS price_unit_price, pr.currency AS price_currency,
       pr.per_base::text AS price_per_base, pr.po_ref AS price_po_ref
FROM inv_replenishment_rules r
JOIN inv_items i ON i.item_id = r.item_id AND i.entity_id = r.entity_id
JOIN inv_warehouses w ON w.warehouse_id = r.warehouse_id AND w.entity_id = r.entity_id
LEFT JOIN parties v ON v.party_id = r.preferred_vendor_party_id AND v.entity_id = r.entity_id
LEFT JOIN LATERAL (
    SELECT SUM(b.qty_physical) AS physical, SUM(b.qty_reserved) AS reserved
    FROM inv_stock_balances b
    WHERE b.entity_id = r.entity_id AND b.item_id = r.item_id AND b.warehouse_id = r.warehouse_id
) st ON true
CROSS JOIN LATERAL (
    SELECT COALESCE(SUM(CASE WHEN f.per_base IS NOT NULL THEN o.outstanding * f.per_base END), 0)
             AS on_order,
           string_agg(DISTINCT CASE WHEN f.per_base IS NULL THEN upper(btrim(l.uom_code)) END, ',')
             AS unconvertible_units
    FROM proc_po_lines l
    JOIN proc_purchase_orders p ON p.po_id = l.po_id AND p.entity_id = l.entity_id
         AND p.lifecycle IN ('SUBMITTED', 'APPROVED', 'PARTIALLY_RECEIVED')
    JOIN catalog_items c ON c.catalog_item_id = l.catalog_item_id AND c.entity_id = l.entity_id
         AND c.inv_item_id = r.item_id
    CROSS JOIN LATERAL (
        SELECT GREATEST(l.ordered_qty - (l.received_qty - l.returned_qty) - l.cancelled_qty, 0)
                 AS outstanding
    ) o
    CROSS JOIN LATERAL (
        SELECT CASE WHEN l.uom_code IS NULL OR upper(btrim(l.uom_code)) = i.base_uom
                    THEN 1::numeric
                    ELSE (SELECT cv.per_base FROM inv_item_uom_conversions cv
                           WHERE cv.item_id = i.item_id AND cv.uom = upper(btrim(l.uom_code)))
               END AS per_base
    ) f
    WHERE l.entity_id = r.entity_id AND l.line_kind = 'GOODS' AND o.outstanding > 0
) oo
CROSS JOIN LATERAL (
    SELECT COALESCE(SUM(GREATEST(
               (sl.ordered_qty - sl.delivered_qty + sl.returned_qty - sl.cancelled_qty)
                 * sl.base_qty_per_uom - COALESCE(rv.qty_outstanding, 0), 0)), 0) AS open_demand
    FROM sales_order_lines sl
    JOIN sales_orders so ON so.sales_order_id = sl.sales_order_id AND so.entity_id = sl.entity_id
    LEFT JOIN inv_reservations rv ON rv.reservation_id = sl.reservation_id
         AND rv.entity_id = sl.entity_id AND rv.state = 'ACTIVE'
    WHERE sl.entity_id = r.entity_id AND sl.inv_item_id = r.item_id
      AND so.lifecycle IN ('CONFIRMED', 'PARTIALLY_DELIVERED')
      AND (so.warehouse_id IS NULL OR so.warehouse_id = r.warehouse_id)
) dm
LEFT JOIN LATERAL (
    SELECT l.unit_price, p.currency, p.po_ref, f.per_base
    FROM proc_po_lines l
    JOIN proc_purchase_orders p ON p.po_id = l.po_id AND p.entity_id = l.entity_id
         AND p.party_id = r.preferred_vendor_party_id
         AND p.lifecycle IN ('APPROVED', 'PARTIALLY_RECEIVED', 'RECEIVED', 'CLOSED')
    JOIN catalog_items c ON c.catalog_item_id = l.catalog_item_id AND c.entity_id = l.entity_id
         AND c.inv_item_id = r.item_id
    JOIN LATERAL (
        SELECT MAX(e.created_at) AS approved_at
        FROM proc_po_events e
        WHERE e.po_id = p.po_id AND e.entity_id = p.entity_id AND e.kind = 'APPROVED'
    ) ap ON ap.approved_at IS NOT NULL
    CROSS JOIN LATERAL (
        SELECT CASE WHEN l.uom_code IS NULL OR upper(btrim(l.uom_code)) = i.base_uom
                    THEN 1::numeric
                    ELSE (SELECT cv.per_base FROM inv_item_uom_conversions cv
                           WHERE cv.item_id = i.item_id AND cv.uom = upper(btrim(l.uom_code)))
               END AS per_base
    ) f
    WHERE l.entity_id = r.entity_id AND l.line_kind = 'GOODS'
    ORDER BY ap.approved_at DESC, p.po_id DESC, l.seq DESC
    LIMIT 1
) pr ON true
WHERE r.entity_id = $1::uuid
  AND i.lifecycle = 'ACTIVE' AND w.lifecycle = 'ACTIVE'
  AND ($2::text IS NULL OR r.warehouse_id = $2::uuid)
  AND ($3::text IS NULL OR r.item_id = $3::uuid)
ORDER BY i.sku, w.code, r.item_id
"#;

/// Cost of goods sold in a range and the stock value at its edges, from the
/// movement spine. Cost of goods sold is the value that left on issues, less the
/// value that came back on returns of an issue (a delivery return). Goods sent
/// back to a vendor are a movement of their own and are not counted. Stock value
/// is the sum of movement values up to a date, which a manual journal to a stock
/// account cannot change.
pub const Q_TURNAROUND_TOTALS: &str = r#"
SELECT COALESCE(SUM(-m.value_delta) FILTER (
           WHERE m.accounting_date >= $2::text::date AND m.accounting_date <= $3::text::date
             AND (m.kind = 'ISSUE' OR (m.kind = 'RETURN_RECEIPT' AND src.kind = 'ISSUE'))), 0)
         ::numeric(28,4)::text AS cogs,
       COALESCE(SUM(m.value_delta) FILTER (WHERE m.accounting_date < $2::text::date), 0)
         ::numeric(28,4)::text AS opening_value,
       COALESCE(SUM(m.value_delta) FILTER (WHERE m.accounting_date <= $3::text::date), 0)
         ::numeric(28,4)::text AS closing_value
FROM inv_stock_movements m
LEFT JOIN inv_stock_movements src
       ON src.movement_id = m.source_movement_id AND src.entity_id = m.entity_id
WHERE m.entity_id = $1::uuid
  AND m.accounting_date <= $3::text::date
  AND ($4::text IS NULL OR m.item_id = $4::uuid)
  AND ($5::text IS NULL OR m.warehouse_id = $5::uuid)
"#;

/// The stock on hand per item and warehouse (all locations) and, newest first,
/// the receipts it is assigned to: each inbound movement is kept only while the
/// quantity of the newer ones is still short of what is on hand.
pub const Q_STOCK_AGING: &str = r#"
WITH bal AS (
    SELECT b.item_id, b.warehouse_id, SUM(b.qty_physical) AS qty, SUM(b.value) AS value
    FROM inv_stock_balances b
    WHERE b.entity_id = $1::uuid
      AND ($2::text IS NULL OR b.warehouse_id = $2::uuid)
      AND ($3::text IS NULL OR b.item_id = $3::uuid)
    GROUP BY b.item_id, b.warehouse_id
    HAVING SUM(b.qty_physical) > 0
), inb AS (
    SELECT m.movement_id, m.item_id, m.warehouse_id, m.accounting_date, m.created_at, m.qty_delta,
           COALESCE(SUM(m.qty_delta) OVER (
               PARTITION BY m.item_id, m.warehouse_id
               ORDER BY m.accounting_date DESC, m.created_at DESC, m.movement_id DESC
               ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING), 0) AS newer_qty
    FROM inv_stock_movements m
    JOIN bal ON bal.item_id = m.item_id AND bal.warehouse_id = m.warehouse_id
    WHERE m.entity_id = $1::uuid AND m.qty_delta > 0
)
SELECT i.item_id::text AS item_id, i.sku, i.name AS item_name, i.base_uom AS uom,
       w.warehouse_id::text AS warehouse_id, w.code AS warehouse_code, w.name AS warehouse_name,
       bal.qty::text AS qty_on_hand, bal.value::numeric(28,4)::text AS value_on_hand,
       inb.accounting_date::text AS received_on, inb.qty_delta::text AS received_qty,
       inb.movement_id::text AS movement_id
FROM bal
JOIN inv_items i ON i.item_id = bal.item_id AND i.entity_id = $1::uuid
JOIN inv_warehouses w ON w.warehouse_id = bal.warehouse_id AND w.entity_id = $1::uuid
LEFT JOIN inb ON inb.item_id = bal.item_id AND inb.warehouse_id = bal.warehouse_id
             AND inb.newer_qty < bal.qty
ORDER BY i.sku, w.code, i.item_id, inb.accounting_date DESC NULLS LAST,
         inb.created_at DESC NULLS LAST, inb.movement_id DESC NULLS LAST
"#;

/// The days from order to the delivery that completed each sales-order line
/// that was completed in the range: the first delivery after which the gross
/// delivered quantity reached the quantity ordered less what was cancelled.
pub const Q_ORDER_CYCLE: &str = r#"
WITH d AS (
    SELECT dl.sales_line_id, del.delivery_date, del.warehouse_id,
           SUM(dl.qty) OVER (
               PARTITION BY dl.sales_line_id
               ORDER BY del.delivery_date, del.created_at, dl.delivery_line_id) AS cum_qty
    FROM sales_delivery_lines dl
    JOIN sales_deliveries del ON del.delivery_id = dl.delivery_id AND del.entity_id = dl.entity_id
    WHERE dl.entity_id = $1::uuid AND del.doc_kind = 'DELIVERY' AND dl.sales_line_id IS NOT NULL
), done AS (
    SELECT DISTINCT ON (sl.sales_line_id)
           sl.sales_line_id, so.order_date, sl.inv_item_id, d.delivery_date, d.warehouse_id
    FROM d
    JOIN sales_order_lines sl ON sl.sales_line_id = d.sales_line_id
    JOIN sales_orders so ON so.sales_order_id = sl.sales_order_id AND so.entity_id = sl.entity_id
    WHERE sl.entity_id = $1::uuid
      AND sl.ordered_qty - sl.cancelled_qty > 0
      AND d.cum_qty >= sl.ordered_qty - sl.cancelled_qty
    ORDER BY sl.sales_line_id, d.delivery_date, d.cum_qty
)
SELECT GREATEST(done.delivery_date - done.order_date, 0)::text AS days,
       done.inv_item_id::text AS item_id, i.sku, i.name AS item_name,
       done.sales_line_id::text AS line_id
FROM done
LEFT JOIN inv_items i ON i.item_id = done.inv_item_id AND i.entity_id = $1::uuid
WHERE done.delivery_date >= $2::text::date AND done.delivery_date <= $3::text::date
  AND ($4::text IS NULL OR done.inv_item_id = $4::uuid)
  AND ($5::text IS NULL OR done.warehouse_id = $5::uuid)
ORDER BY done.sales_line_id
LIMIT $6
"#;

/// The days from approval of the purchase order to the receipt that completed
/// each of its lines, for the lines completed in the range: the first posted
/// receipt after which the gross received quantity reached the quantity ordered
/// less what was cancelled. A receipt dated before the approval counts as zero
/// days. A line of an order that was never approved is not counted.
pub const Q_PO_CYCLE: &str = r#"
WITH rc AS (
    SELECT rl.po_line_id, r.receipt_id, r.doc_date,
           SUM(rl.quantity) OVER (
               PARTITION BY rl.po_line_id
               ORDER BY r.doc_date, r.created_at, rl.receipt_line_id) AS cum_qty
    FROM proc_receipt_lines rl
    JOIN proc_receipts r ON r.receipt_id = rl.receipt_id AND r.entity_id = rl.entity_id
    WHERE rl.entity_id = $1::uuid AND r.doc_kind = 'RECEIPT' AND r.lifecycle = 'POSTED'
), done AS (
    SELECT DISTINCT ON (l.po_line_id)
           l.po_line_id, l.po_id, l.catalog_item_id, rc.receipt_id, rc.doc_date
    FROM rc
    JOIN proc_po_lines l ON l.po_line_id = rc.po_line_id AND l.entity_id = $1::uuid
    WHERE l.ordered_qty - l.cancelled_qty > 0
      AND rc.cum_qty >= l.ordered_qty - l.cancelled_qty
    ORDER BY l.po_line_id, rc.doc_date, rc.cum_qty
)
SELECT GREATEST(done.doc_date - (ap.approved_at AT TIME ZONE 'UTC')::date, 0)::text AS days,
       c.inv_item_id::text AS item_id, i.sku, i.name AS item_name,
       done.po_line_id::text AS line_id
FROM done
CROSS JOIN LATERAL (
    SELECT MAX(e.created_at) AS approved_at
    FROM proc_po_events e
    WHERE e.po_id = done.po_id AND e.entity_id = $1::uuid AND e.kind = 'APPROVED'
) ap
LEFT JOIN catalog_items c ON c.catalog_item_id = done.catalog_item_id AND c.entity_id = $1::uuid
LEFT JOIN inv_items i ON i.item_id = c.inv_item_id AND i.entity_id = $1::uuid
WHERE ap.approved_at IS NOT NULL
  AND done.doc_date >= $2::text::date AND done.doc_date <= $3::text::date
  AND ($4::text IS NULL OR c.inv_item_id = $4::uuid)
  AND ($5::text IS NULL OR EXISTS (
        SELECT 1 FROM inv_source_documents sd
        JOIN inv_stock_movements m
          ON m.source_document_id = sd.source_document_id AND m.entity_id = sd.entity_id
        WHERE sd.entity_id = $1::uuid AND sd.kind = 'PURCHASE_RECEIPT'
          AND sd.external_ref = 'proc-receipt:' || done.receipt_id::text
          AND m.warehouse_id = $5::uuid))
ORDER BY done.po_line_id
LIMIT $6
"#;

/// The lead time each item's reorder rules declare (the shortest and the longest
/// when several warehouses declare different ones).
pub const Q_LEAD_TIMES: &str = r#"
SELECT r.item_id::text AS item_id, MIN(r.lead_time_days)::text AS min_days,
       MAX(r.lead_time_days)::text AS max_days
FROM inv_replenishment_rules r
WHERE r.entity_id = $1::uuid
  AND ($2::text IS NULL OR r.warehouse_id = $2::uuid)
  AND ($3::text IS NULL OR r.item_id = $3::uuid)
GROUP BY r.item_id
"#;

/// Every statement of this module with the output columns it is ordered by, so
/// the database test can run each against the real schema.
pub const QUERIES: &[(&str, &str, &str)] = &[
    (
        "reorder_rules",
        Q_REORDER_RULES,
        "sku, warehouse_code, item_id",
    ),
    ("turnaround_totals", Q_TURNAROUND_TOTALS, "cogs"),
    ("stock_aging", Q_STOCK_AGING, "sku, warehouse_code, item_id"),
    ("order_cycle", Q_ORDER_CYCLE, "line_id"),
    ("po_cycle", Q_PO_CYCLE, "line_id"),
    ("lead_times", Q_LEAD_TIMES, "item_id"),
];

// ---------------------------------------------------------------------------
// Reorder suggestions
// ---------------------------------------------------------------------------

/// One reorder rule judged against the stock and the orders. `suggested_qty` is
/// set when the rule is due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderLine {
    pub item_id: Uuid,
    pub sku: String,
    pub item_name: String,
    /// The item's base unit, the unit of every quantity here.
    pub uom: String,
    pub warehouse_id: Uuid,
    pub warehouse_code: String,
    pub warehouse_name: String,
    pub reorder_point: Decimal,
    pub reorder_qty: Decimal,
    pub lead_time_days: i32,
    pub rule_version: i64,
    pub preferred_vendor_party_id: Option<Uuid>,
    pub vendor_name: Option<String>,
    pub physical: Decimal,
    pub reserved: Decimal,
    pub on_order: Decimal,
    pub open_demand: Decimal,
    pub projected: Decimal,
    pub suggested_qty: Option<Decimal>,
    /// The approved price per base unit, stated only when it is exact to four
    /// places in the base unit.
    pub last_price: Option<Decimal>,
    pub currency: Option<String>,
    pub price_po_ref: Option<String>,
}

/// A rule that could not be judged: an open order line is in a unit the item has
/// no conversion for, so what is on order is unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderException {
    pub item_id: Uuid,
    pub sku: String,
    pub item_name: String,
    pub warehouse_id: Uuid,
    pub warehouse_code: String,
    pub warehouse_name: String,
    pub reason: &'static str,
    pub units: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReorderReport {
    pub lines: Vec<ReorderLine>,
    pub exceptions: Vec<ReorderException>,
}

/// The price per base unit, when the purchase unit converts and the converted
/// price is exact to the four places a purchase order price takes.
fn price_per_base(unit_price: &Decimal, per_base: Option<&Decimal>) -> Option<Decimal> {
    let factor = per_base?;
    if *factor == Decimal::ONE {
        return Some(*unit_price);
    }
    let converted = unit_price.checked_div(*factor)?.round_dp(4);
    (converted.checked_mul(*factor)? == *unit_price).then_some(converted)
}

/// Judge every reorder rule of the entity (narrowed to a warehouse or an item).
pub async fn reorder_report(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    warehouse_id: Option<&Uuid>,
    item_id: Option<&Uuid>,
) -> Result<ReorderReport, InventoryError> {
    let rows = crate::db::observe::query_all(
        tx,
        ru::stmt(
            Q_REORDER_RULES,
            vec![
                entity_id.to_string().into(),
                opt_uuid_text(warehouse_id),
                opt_uuid_text(item_id),
            ],
        ),
    )
    .await
    .map_err(InventoryError::storage)?;
    let mut report = ReorderReport::default();
    for row in &rows {
        let item_id = ru::req_uuid(row, "item_id")?;
        let warehouse_id = ru::req_uuid(row, "warehouse_id")?;
        let sku = ru::req_str(row, "sku")?;
        let item_name = ru::req_str(row, "item_name")?;
        let warehouse_code = ru::req_str(row, "warehouse_code")?;
        let warehouse_name = ru::req_str(row, "warehouse_name")?;
        if let Some(units) = ru::opt_str(row, "unconvertible_units")? {
            report.exceptions.push(ReorderException {
                item_id,
                sku,
                item_name,
                warehouse_id,
                warehouse_code,
                warehouse_name,
                reason: "unit_not_convertible",
                units: units.split(',').map(str::to_string).collect(),
            });
            continue;
        }
        let input = turnaround::ReorderInput {
            physical: dec_col(row, "physical")?,
            reserved: dec_col(row, "reserved")?,
            on_order: dec_col(row, "on_order")?,
            open_demand: dec_col(row, "open_demand")?,
            reorder_point: dec_col(row, "reorder_point")?,
            reorder_qty: dec_col(row, "reorder_qty")?,
        };
        let judged = turnaround::suggest(&input).map_err(map_arith)?;
        let per_base = opt_dec_col(row, "price_per_base")?;
        let last_price = match opt_dec_col(row, "price_unit_price")? {
            Some(price) => price_per_base(&price, per_base.as_ref()),
            None => None,
        };
        let currency = last_price
            .and(ru::opt_str(row, "price_currency")?)
            .filter(|c| !c.is_empty());
        let price_po_ref = last_price
            .and(ru::opt_str(row, "price_po_ref")?)
            .filter(|c| !c.is_empty());
        report.lines.push(ReorderLine {
            item_id,
            sku,
            item_name,
            uom: ru::req_str(row, "uom")?,
            warehouse_id,
            warehouse_code,
            warehouse_name,
            reorder_point: input.reorder_point,
            reorder_qty: input.reorder_qty,
            lead_time_days: i32::try_from(ru::req_i64(row, "lead_time_days")?)
                .map_err(|_| InventoryError::dependency("lead_time_days_decode"))?,
            rule_version: ru::req_i64(row, "row_version")?,
            preferred_vendor_party_id: ru::opt_uuid(row, "preferred_vendor_party_id")?,
            vendor_name: ru::opt_str(row, "vendor_name")?,
            physical: input.physical,
            reserved: input.reserved,
            on_order: input.on_order,
            open_demand: input.open_demand,
            projected: judged.projected,
            suggested_qty: judged.suggested_qty,
            last_price,
            currency,
            price_po_ref,
        });
    }
    Ok(report)
}

// ---------------------------------------------------------------------------
// Turns and days on hand
// ---------------------------------------------------------------------------

/// The figures for a date range. `turns` and `days_on_hand` are `None` when
/// there is not enough activity to state them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnaroundFigures {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub days: u32,
    pub cogs: Decimal,
    pub opening_value: Decimal,
    pub closing_value: Decimal,
    pub average_value: Decimal,
    pub turns: Option<Decimal>,
    pub days_on_hand: Option<Decimal>,
}

/// Check a range and return its length in whole days (both ends included).
pub fn range_days(from: NaiveDate, to: NaiveDate) -> Result<u32, InventoryError> {
    if to < from {
        return Err(InventoryError::forbidden("range_invalid"));
    }
    let days = (to - from).num_days() + 1;
    if days > MAX_RANGE_DAYS {
        return Err(InventoryError::forbidden("range_too_long"));
    }
    u32::try_from(days).map_err(|_| InventoryError::forbidden("range_too_long"))
}

pub async fn turnaround(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    from: NaiveDate,
    to: NaiveDate,
    item_id: Option<&Uuid>,
    warehouse_id: Option<&Uuid>,
) -> Result<TurnaroundFigures, InventoryError> {
    let days = range_days(from, to)?;
    let row = crate::db::observe::query_one(
        tx,
        ru::stmt(
            Q_TURNAROUND_TOTALS,
            vec![
                entity_id.to_string().into(),
                from.to_string().into(),
                to.to_string().into(),
                opt_uuid_text(item_id),
                opt_uuid_text(warehouse_id),
            ],
        ),
    )
    .await
    .map_err(InventoryError::storage)?
    .ok_or_else(|| InventoryError::dependency("turnaround_totals_missing"))?;
    let cogs = dec_col(&row, "cogs")?;
    let opening_value = dec_col(&row, "opening_value")?;
    let closing_value = dec_col(&row, "closing_value")?;
    let average_value = opening_value
        .checked_add(closing_value)
        .and_then(|sum| sum.checked_div(Decimal::TWO))
        .ok_or_else(|| InventoryError::dependency("turnaround_overflow"))?;
    Ok(TurnaroundFigures {
        from,
        to,
        days,
        turns: turnaround::turns(&cogs, &opening_value, &closing_value).map_err(map_arith)?,
        days_on_hand: turnaround::days_on_hand(days, &cogs, &opening_value, &closing_value)
            .map_err(map_arith)?,
        cogs,
        opening_value,
        closing_value,
        average_value,
    })
}

// ---------------------------------------------------------------------------
// Stock aging
// ---------------------------------------------------------------------------

/// One item at one warehouse with its on-hand stock aged into the buckets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgingRow {
    pub item_id: Uuid,
    pub sku: String,
    pub item_name: String,
    pub uom: String,
    pub warehouse_id: Uuid,
    pub warehouse_code: String,
    pub warehouse_name: String,
    pub qty_on_hand: Decimal,
    pub value_on_hand: Decimal,
    pub aged: turnaround::Aged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgingReport {
    pub as_of: NaiveDate,
    pub rows: Vec<AgingRow>,
    /// The buckets summed over every row.
    pub totals: turnaround::Aged,
}

fn add_aged(total: &mut turnaround::Aged, part: &turnaround::Aged) -> Result<(), InventoryError> {
    for bucket in 0..5 {
        total.qty[bucket] = total.qty[bucket]
            .checked_add(part.qty[bucket])
            .ok_or_else(|| InventoryError::dependency("turnaround_overflow"))?;
        total.value[bucket] = total.value[bucket]
            .checked_add(part.value[bucket])
            .ok_or_else(|| InventoryError::dependency("turnaround_overflow"))?;
    }
    Ok(())
}

/// Age the stock on hand to `today` (whole UTC days since each receipt's
/// accounting date), under weighted-average costing: the stock on hand is
/// assigned to the most recent receipts first.
pub async fn stock_aging(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    today: NaiveDate,
    item_id: Option<&Uuid>,
    warehouse_id: Option<&Uuid>,
) -> Result<AgingReport, InventoryError> {
    let found = crate::db::observe::query_all(
        tx,
        ru::stmt(
            Q_STOCK_AGING,
            vec![
                entity_id.to_string().into(),
                opt_uuid_text(warehouse_id),
                opt_uuid_text(item_id),
            ],
        ),
    )
    .await
    .map_err(InventoryError::storage)?;
    struct Pending {
        item_id: Uuid,
        sku: String,
        item_name: String,
        uom: String,
        warehouse_id: Uuid,
        warehouse_code: String,
        warehouse_name: String,
        qty: Decimal,
        value: Decimal,
        receipts: Vec<(u32, Decimal)>,
    }
    let mut pending: Vec<Pending> = Vec::new();
    for row in &found {
        let key = (
            ru::req_uuid(row, "item_id")?,
            ru::req_uuid(row, "warehouse_id")?,
        );
        if pending
            .last()
            .is_none_or(|p| (p.item_id, p.warehouse_id) != key)
        {
            pending.push(Pending {
                item_id: key.0,
                sku: ru::req_str(row, "sku")?,
                item_name: ru::req_str(row, "item_name")?,
                uom: ru::req_str(row, "uom")?,
                warehouse_id: key.1,
                warehouse_code: ru::req_str(row, "warehouse_code")?,
                warehouse_name: ru::req_str(row, "warehouse_name")?,
                qty: dec_col(row, "qty_on_hand")?,
                value: dec_col(row, "value_on_hand")?,
                receipts: Vec::new(),
            });
        }
        if ru::opt_str(row, "received_on")?.is_some() {
            let received = date_col(row, "received_on")?;
            let age = u32::try_from((today - received).num_days().max(0))
                .map_err(|_| InventoryError::dependency("age_decode"))?;
            let qty = dec_col(row, "received_qty")?;
            if let Some(last) = pending.last_mut() {
                last.receipts.push((age, qty));
            }
        }
    }
    let mut totals = turnaround::Aged {
        qty: [Decimal::ZERO; 5],
        value: [Decimal::ZERO; 5],
    };
    let mut rows = Vec::with_capacity(pending.len());
    for p in pending {
        let aged = turnaround::age_buckets(&p.qty, &p.value, &p.receipts).map_err(map_arith)?;
        add_aged(&mut totals, &aged)?;
        rows.push(AgingRow {
            item_id: p.item_id,
            sku: p.sku,
            item_name: p.item_name,
            uom: p.uom,
            warehouse_id: p.warehouse_id,
            warehouse_code: p.warehouse_code,
            warehouse_name: p.warehouse_name,
            qty_on_hand: p.qty,
            value_on_hand: p.value,
            aged,
        });
    }
    Ok(AgingReport {
        as_of: today,
        rows,
        totals,
    })
}

// ---------------------------------------------------------------------------
// Order and purchase cycles
// ---------------------------------------------------------------------------

/// The cycle statistics of one stock item (or of the lines that are not stock
/// items, `item_id` `None`). `declared_lead_time_*` is set for the purchase
/// cycle only, from the item's reorder rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleGroup {
    pub item_id: Option<Uuid>,
    pub sku: Option<String>,
    pub item_name: Option<String>,
    pub stats: turnaround::CycleStats,
    pub declared_lead_time_min_days: Option<i32>,
    pub declared_lead_time_max_days: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleReport {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub overall: Option<turnaround::CycleStats>,
    pub groups: Vec<CycleGroup>,
}

/// The whole-day durations of the lines of one item (or of the lines that name
/// no stock item), while a cycle read collects them.
struct ItemDays {
    item: Option<Uuid>,
    sku: Option<String>,
    name: Option<String>,
    days: Vec<u32>,
}

/// What a cycle read is asked.
struct CycleQuery<'a> {
    sql: &'static str,
    with_lead_times: bool,
    entity_id: &'a Uuid,
    from: NaiveDate,
    to: NaiveDate,
    item_id: Option<&'a Uuid>,
    warehouse_id: Option<&'a Uuid>,
}

async fn cycle(tx: &DatabaseTransaction, q: CycleQuery<'_>) -> Result<CycleReport, InventoryError> {
    let CycleQuery {
        sql,
        with_lead_times,
        entity_id,
        from,
        to,
        item_id,
        warehouse_id,
    } = q;
    range_days(from, to)?;
    let found = crate::db::observe::query_all(
        tx,
        ru::stmt(
            sql,
            vec![
                entity_id.to_string().into(),
                from.to_string().into(),
                to.to_string().into(),
                opt_uuid_text(item_id),
                opt_uuid_text(warehouse_id),
                (MAX_CYCLE_ROWS + 1).into(),
            ],
        ),
    )
    .await
    .map_err(InventoryError::storage)?;
    if found.len() as i64 > MAX_CYCLE_ROWS {
        return Err(InventoryError::forbidden("range_too_large"));
    }
    let mut all: Vec<u32> = Vec::with_capacity(found.len());
    let mut by_item: Vec<ItemDays> = Vec::new();
    let mut index: HashMap<Option<Uuid>, usize> = HashMap::new();
    for row in &found {
        let days = u32::try_from(ru::req_i64(row, "days")?)
            .map_err(|_| InventoryError::dependency("days_decode"))?;
        let item = ru::opt_uuid(row, "item_id")?;
        all.push(days);
        match index.get(&item) {
            Some(at) => by_item[*at].days.push(days),
            None => {
                index.insert(item, by_item.len());
                by_item.push(ItemDays {
                    item,
                    sku: ru::opt_str(row, "sku")?,
                    name: ru::opt_str(row, "item_name")?,
                    days: vec![days],
                });
            }
        }
    }
    let lead_times = if with_lead_times {
        let rules = crate::db::observe::query_all(
            tx,
            ru::stmt(
                Q_LEAD_TIMES,
                vec![
                    entity_id.to_string().into(),
                    opt_uuid_text(warehouse_id),
                    opt_uuid_text(item_id),
                ],
            ),
        )
        .await
        .map_err(InventoryError::storage)?;
        let mut map = Vec::with_capacity(rules.len());
        for rule in &rules {
            let min = i32::try_from(ru::req_i64(rule, "min_days")?)
                .map_err(|_| InventoryError::dependency("lead_time_days_decode"))?;
            let max = i32::try_from(ru::req_i64(rule, "max_days")?)
                .map_err(|_| InventoryError::dependency("lead_time_days_decode"))?;
            map.push((ru::req_uuid(rule, "item_id")?, min, max));
        }
        map
    } else {
        Vec::new()
    };
    let mut groups = Vec::with_capacity(by_item.len());
    for entry in by_item {
        let Some(stats) = turnaround::cycle_stats(&entry.days).map_err(map_arith)? else {
            continue;
        };
        let item = entry.item;
        let declared = item.and_then(|i| lead_times.iter().find(|l| l.0 == i));
        groups.push(CycleGroup {
            item_id: item,
            sku: entry.sku,
            item_name: entry.name,
            stats,
            declared_lead_time_min_days: declared.map(|l| l.1),
            declared_lead_time_max_days: declared.map(|l| l.2),
        });
    }
    groups.sort_by(|a, b| {
        a.sku
            .cmp(&b.sku)
            .then_with(|| a.item_name.cmp(&b.item_name))
            .then_with(|| a.item_id.cmp(&b.item_id))
    });
    Ok(CycleReport {
        from,
        to,
        overall: turnaround::cycle_stats(&all).map_err(map_arith)?,
        groups,
    })
}

/// Days from sales-order date to the delivery that completed each line.
pub async fn order_cycle(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    from: NaiveDate,
    to: NaiveDate,
    item_id: Option<&Uuid>,
    warehouse_id: Option<&Uuid>,
) -> Result<CycleReport, InventoryError> {
    cycle(
        tx,
        CycleQuery {
            sql: Q_ORDER_CYCLE,
            with_lead_times: false,
            entity_id,
            from,
            to,
            item_id,
            warehouse_id,
        },
    )
    .await
}

/// Days from purchase-order approval to the receipt that completed each line,
/// with the lead time each item's reorder rules declare.
pub async fn po_cycle(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    from: NaiveDate,
    to: NaiveDate,
    item_id: Option<&Uuid>,
    warehouse_id: Option<&Uuid>,
) -> Result<CycleReport, InventoryError> {
    cycle(
        tx,
        CycleQuery {
            sql: Q_PO_CYCLE,
            with_lead_times: true,
            entity_id,
            from,
            to,
            item_id,
            warehouse_id,
        },
    )
    .await
}
