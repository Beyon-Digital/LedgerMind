//! Statement-layer persistence for `finance::sales`: raw SQL with
//! `::uuid`/`::numeric`/`::date`/`::jsonb` binds and `::text` decode casts,
//! mirroring the procurement lane. Every UPDATE carries
//! `row_version = row_version + 1` so the guard triggers hold, and every read
//! of an order, line, party, catalog item or warehouse filters by the caller's
//! entity, so an id of another entity reads exactly like an unknown one.

use std::collections::HashMap;

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use uuid::Uuid;

use crate::finance::context::AccountingDate;

use super::error::SalesError;
use super::rowutil::{opt_dec, opt_str, opt_uuid, req_dec, req_i64, req_str, req_uuid, stmt, ts};
use super::types::*;

fn opt_v(v: &Option<Uuid>) -> sea_orm::Value {
    v.map(|u| u.to_string()).into()
}

fn opt_s(v: &Option<String>) -> sea_orm::Value {
    v.clone().into()
}

fn req_date(row: &QueryResult, col: &str) -> Result<AccountingDate, SalesError> {
    AccountingDate::parse(&req_str(row, col)?)
        .map_err(|_| SalesError::dependency(format!("{col}_decode")))
}

fn opt_date(row: &QueryResult, col: &str) -> Result<Option<AccountingDate>, SalesError> {
    opt_str(row, col)?
        .map(|v| {
            AccountingDate::parse(&v).map_err(|_| SalesError::dependency(format!("{col}_decode")))
        })
        .transpose()
}

fn opt_date_v(v: &Option<AccountingDate>) -> sea_orm::Value {
    v.map(|d| d.to_db_string()).into()
}

// ===========================================================================
// sales_orders
// ===========================================================================

const ORDER_COLS: &str = "sales_order_id::text, entity_id::text, book_id::text, party_id::text, \
     order_number, order_ref, order_ref_norm, order_date::text, requested_date::text, currency, \
     warehouse_id::text, lifecycle, reserve_stock::text AS reserve_stock, ordered_total::text, \
     memo, confirmed_command_id::text, confirmed_at, closed_command_id::text, closed_at, \
     event_seq::text, created_command_id::text, created_by_kind, created_by_id::text, \
     row_version::text";

fn order_decode(r: &QueryResult) -> Result<SalesOrder, SalesError> {
    Ok(SalesOrder {
        sales_order_id: req_uuid(r, "sales_order_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        book_id: req_uuid(r, "book_id")?,
        party_id: req_uuid(r, "party_id")?,
        order_number: opt_str(r, "order_number")?,
        order_ref: opt_str(r, "order_ref")?,
        order_ref_norm: opt_str(r, "order_ref_norm")?,
        order_date: req_date(r, "order_date")?,
        requested_date: opt_date(r, "requested_date")?,
        currency: req_str(r, "currency")?,
        warehouse_id: opt_uuid(r, "warehouse_id")?,
        lifecycle: OrderLifecycle::parse(&req_str(r, "lifecycle")?)
            .ok_or_else(|| SalesError::dependency("lifecycle_decode"))?,
        reserve_stock: req_str(r, "reserve_stock")? == "true",
        ordered_total: req_dec(r, "ordered_total")?,
        memo: opt_str(r, "memo")?,
        confirmed_command_id: opt_uuid(r, "confirmed_command_id")?,
        confirmed_at: ts(r, "confirmed_at"),
        closed_command_id: opt_uuid(r, "closed_command_id")?,
        closed_at: ts(r, "closed_at"),
        event_seq: req_i64(r, "event_seq")?,
        created_command_id: req_uuid(r, "created_command_id")?,
        created_by_kind: req_str(r, "created_by_kind")?,
        created_by_id: req_uuid(r, "created_by_id")?,
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn get_order(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    order_id: &Uuid,
) -> Result<Option<SalesOrder>, SalesError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {ORDER_COLS} FROM sales_orders \
             WHERE entity_id = $1::uuid AND sales_order_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), order_id.to_string().into()],
    ))
    .await?
    .map(|r| order_decode(&r))
    .transpose()
}

/// The order under `FOR UPDATE`: the first lock of every command on an order.
pub async fn get_order_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    order_id: &Uuid,
) -> Result<Option<SalesOrder>, SalesError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {ORDER_COLS} FROM sales_orders \
             WHERE entity_id = $1::uuid AND sales_order_id = $2::uuid FOR UPDATE"
        ),
        vec![entity_id.to_string().into(), order_id.to_string().into()],
    ))
    .await?
    .map(|r| order_decode(&r))
    .transpose()
}

pub async fn insert_order(
    tx: &DatabaseTransaction,
    o: &SalesOrder,
) -> Result<SalesOrder, SalesError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "INSERT INTO sales_orders (sales_order_id, entity_id, book_id, party_id, \
                 order_ref, order_ref_norm, order_date, requested_date, currency, warehouse_id, \
                 lifecycle, reserve_stock, ordered_total, memo, event_seq, created_command_id, \
                 created_by_kind, created_by_id) \
                 VALUES ($1::uuid,$2::uuid,$3::uuid,$4::uuid,$5,$6,$7::date,$8::date,$9,$10::uuid,\
                 $11,$12,$13::numeric,$14,$15,$16::uuid,$17,$18::uuid) \
                 ON CONFLICT (sales_order_id) DO NOTHING RETURNING {ORDER_COLS}"
            ),
            vec![
                o.sales_order_id.to_string().into(),
                o.entity_id.to_string().into(),
                o.book_id.to_string().into(),
                o.party_id.to_string().into(),
                opt_s(&o.order_ref),
                opt_s(&o.order_ref_norm),
                o.order_date.to_db_string().into(),
                opt_date_v(&o.requested_date),
                o.currency.clone().into(),
                opt_v(&o.warehouse_id),
                o.lifecycle.as_str().into(),
                o.reserve_stock.into(),
                o.ordered_total.to_string().into(),
                opt_s(&o.memo),
                o.event_seq.into(),
                o.created_command_id.to_string().into(),
                o.created_by_kind.clone().into(),
                o.created_by_id.to_string().into(),
            ],
        ))
        .await?;
    match row {
        Some(r) => order_decode(&r),
        None => get_order(tx, &o.entity_id, &o.sales_order_id)
            .await?
            .ok_or_else(|| SalesError::dependency("order_converge")),
    }
}

/// Replace a draft's terms. The guard refuses any order that left DRAFT.
pub async fn update_order_terms(
    tx: &DatabaseTransaction,
    order: &SalesOrder,
    ordered_total: Decimal,
    event_seq: i64,
) -> Result<SalesOrder, SalesError> {
    tx.query_one(stmt(
        &format!(
            "UPDATE sales_orders SET party_id = $2::uuid, order_ref = $3, order_ref_norm = $4, \
             order_date = $5::date, requested_date = $6::date, warehouse_id = $7::uuid, \
             reserve_stock = $8, ordered_total = $9::numeric, memo = $10, event_seq = $11, \
             row_version = row_version + 1 \
             WHERE sales_order_id = $1::uuid RETURNING {ORDER_COLS}"
        ),
        vec![
            order.sales_order_id.to_string().into(),
            order.party_id.to_string().into(),
            opt_s(&order.order_ref),
            opt_s(&order.order_ref_norm),
            order.order_date.to_db_string().into(),
            opt_date_v(&order.requested_date),
            opt_v(&order.warehouse_id),
            order.reserve_stock.into(),
            ordered_total.to_string().into(),
            opt_s(&order.memo),
            event_seq.into(),
        ],
    ))
    .await?
    .map(|r| order_decode(&r))
    .ok_or_else(|| SalesError::version_conflict("sales_orders", order.sales_order_id))?
}

/// What a state change stamps besides the lifecycle.
#[derive(Default)]
pub struct StateStamps<'a> {
    /// The number assigned at confirm.
    pub order_number: Option<&'a str>,
    /// The confirming command (stamps `confirmed_at`).
    pub confirmed_by: Option<Uuid>,
    /// The closing or cancelling command (stamps `closed_at`).
    pub closed_by: Option<Uuid>,
}

pub async fn update_order_state(
    tx: &DatabaseTransaction,
    order_id: &Uuid,
    lifecycle: OrderLifecycle,
    event_seq: i64,
    stamps: StateStamps<'_>,
) -> Result<SalesOrder, SalesError> {
    tx.query_one(stmt(
        &format!(
            "UPDATE sales_orders SET lifecycle = $2, event_seq = $3, \
             order_number = COALESCE($4::text, order_number), \
             confirmed_command_id = COALESCE($5::uuid, confirmed_command_id), \
             confirmed_at = CASE WHEN $5::uuid IS NOT NULL THEN NOW() ELSE confirmed_at END, \
             closed_command_id = COALESCE($6::uuid, closed_command_id), \
             closed_at = CASE WHEN $6::uuid IS NOT NULL THEN NOW() ELSE closed_at END, \
             row_version = row_version + 1 \
             WHERE sales_order_id = $1::uuid RETURNING {ORDER_COLS}"
        ),
        vec![
            order_id.to_string().into(),
            lifecycle.as_str().into(),
            event_seq.into(),
            stamps.order_number.map(str::to_string).into(),
            stamps.confirmed_by.map(|u| u.to_string()).into(),
            stamps.closed_by.map(|u| u.to_string()).into(),
        ],
    ))
    .await?
    .map(|r| order_decode(&r))
    .ok_or_else(|| SalesError::version_conflict("sales_orders", order_id))?
}

/// Another of the customer's orders already carries `ref_norm`.
pub async fn order_ref_in_use(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    ref_norm: &str,
    except: Option<&Uuid>,
) -> Result<bool, SalesError> {
    Ok(tx
        .query_one(stmt(
            "SELECT 1 AS one FROM sales_orders \
             WHERE entity_id = $1::uuid AND party_id = $2::uuid AND order_ref_norm = $3 \
               AND ($4::uuid IS NULL OR sales_order_id <> $4::uuid)",
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                ref_norm.to_string().into(),
                except.map(|u| u.to_string()).into(),
            ],
        ))
        .await?
        .is_some())
}

/// The next order number of the entity. The counter row is the lock: two
/// confirms of different orders queue on it and each gets its own number, and a
/// confirm that rolls back leaves no gap.
pub async fn next_order_number(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
) -> Result<i64, SalesError> {
    let row = tx
        .query_one(stmt(
            "INSERT INTO sales_order_counters (entity_id, last_number) \
             VALUES ($1::uuid, 1) \
             ON CONFLICT (entity_id) DO UPDATE \
                SET last_number = sales_order_counters.last_number + 1 \
             RETURNING last_number::text AS last_number",
            vec![entity_id.to_string().into()],
        ))
        .await?
        .ok_or_else(|| SalesError::dependency("order_counter_missing"))?;
    req_i64(&row, "last_number")
}

// ===========================================================================
// sales_order_lines
// ===========================================================================

const LINE_COLS: &str = "sales_line_id::text, entity_id::text, sales_order_id::text, seq::text, \
     catalog_item_id::text, inv_item_id::text, description, uom_code, ordered_qty::text, \
     base_qty_per_uom::text, unit_price::text, discount_percent::text, tax_code, \
     extended_amount::text, delivered_qty::text, returned_qty::text, cancelled_qty::text, \
     reservation_id::text, row_version::text";

fn line_decode(r: &QueryResult) -> Result<SalesLine, SalesError> {
    Ok(SalesLine {
        sales_line_id: req_uuid(r, "sales_line_id")?,
        entity_id: req_uuid(r, "entity_id")?,
        sales_order_id: req_uuid(r, "sales_order_id")?,
        seq: i32::try_from(req_i64(r, "seq")?).map_err(|_| SalesError::dependency("seq_decode"))?,
        catalog_item_id: opt_uuid(r, "catalog_item_id")?,
        inv_item_id: opt_uuid(r, "inv_item_id")?,
        description: req_str(r, "description")?,
        uom_code: opt_str(r, "uom_code")?,
        ordered_qty: req_dec(r, "ordered_qty")?,
        base_qty_per_uom: opt_dec(r, "base_qty_per_uom")?,
        unit_price: req_dec(r, "unit_price")?,
        discount_percent: req_dec(r, "discount_percent")?,
        tax_code: opt_str(r, "tax_code")?,
        extended_amount: req_dec(r, "extended_amount")?,
        delivered_qty: req_dec(r, "delivered_qty")?,
        returned_qty: req_dec(r, "returned_qty")?,
        cancelled_qty: req_dec(r, "cancelled_qty")?,
        reservation_id: opt_uuid(r, "reservation_id")?,
        row_version: req_i64(r, "row_version")?,
    })
}

pub async fn insert_line(tx: &DatabaseTransaction, l: &SalesLine) -> Result<(), SalesError> {
    tx.execute(stmt(
        "INSERT INTO sales_order_lines (sales_line_id, entity_id, sales_order_id, seq, \
         catalog_item_id, description, uom_code, ordered_qty, unit_price, discount_percent, \
         tax_code, extended_amount) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::uuid,$6,$7,$8::numeric,$9::numeric,\
         $10::numeric,$11,$12::numeric)",
        vec![
            l.sales_line_id.to_string().into(),
            l.entity_id.to_string().into(),
            l.sales_order_id.to_string().into(),
            l.seq.into(),
            opt_v(&l.catalog_item_id),
            l.description.clone().into(),
            opt_s(&l.uom_code),
            l.ordered_qty.to_string().into(),
            l.unit_price.to_string().into(),
            l.discount_percent.to_string().into(),
            opt_s(&l.tax_code),
            l.extended_amount.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

/// A draft is edited by replacing its lines; the guard refuses the delete once
/// the order has left DRAFT.
pub async fn delete_lines(tx: &DatabaseTransaction, order_id: &Uuid) -> Result<(), SalesError> {
    tx.execute(stmt(
        "DELETE FROM sales_order_lines WHERE sales_order_id = $1::uuid",
        vec![order_id.to_string().into()],
    ))
    .await?;
    Ok(())
}

pub async fn list_lines(
    tx: &DatabaseTransaction,
    order_id: &Uuid,
) -> Result<Vec<SalesLine>, SalesError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {LINE_COLS} FROM sales_order_lines WHERE sales_order_id = $1::uuid ORDER BY seq"
        ),
        vec![order_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(line_decode)
    .collect()
}

/// The lines in `seq` order under `FOR UPDATE`: every writer locks the same
/// set in the same order, after the header.
pub async fn list_lines_for_update(
    tx: &DatabaseTransaction,
    order_id: &Uuid,
) -> Result<Vec<SalesLine>, SalesError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {LINE_COLS} FROM sales_order_lines WHERE sales_order_id = $1::uuid \
             ORDER BY seq FOR UPDATE"
        ),
        vec![order_id.to_string().into()],
    ))
    .await?
    .iter()
    .map(line_decode)
    .collect()
}

/// Confirm resolves each stock line once: the item, its unit factor and, when
/// stock is reserved, the reservation.
pub async fn freeze_line_stock(
    tx: &DatabaseTransaction,
    line_id: &Uuid,
    inv_item_id: &Uuid,
    base_qty_per_uom: Decimal,
    reservation_id: Option<Uuid>,
) -> Result<(), SalesError> {
    tx.execute(stmt(
        "UPDATE sales_order_lines SET inv_item_id = $2::uuid, base_qty_per_uom = $3::numeric, \
         reservation_id = $4::uuid, row_version = row_version + 1 \
         WHERE sales_line_id = $1::uuid",
        vec![
            line_id.to_string().into(),
            inv_item_id.to_string().into(),
            base_qty_per_uom.to_string().into(),
            opt_v(&reservation_id),
        ],
    ))
    .await?;
    Ok(())
}

/// The only writer of the delivered, returned and cancelled counters. Deltas
/// are never negative (the guard's monotonicity is the backstop); a return is a
/// positive delta on `returned_qty`.
pub async fn add_line_counters(
    tx: &DatabaseTransaction,
    line_id: &Uuid,
    d_delivered: Decimal,
    d_returned: Decimal,
    d_cancelled: Decimal,
) -> Result<SalesLine, SalesError> {
    tx.query_one(stmt(
        &format!(
            "UPDATE sales_order_lines SET delivered_qty = delivered_qty + $2::numeric, \
             returned_qty = returned_qty + $3::numeric, \
             cancelled_qty = cancelled_qty + $4::numeric, row_version = row_version + 1 \
             WHERE sales_line_id = $1::uuid RETURNING {LINE_COLS}"
        ),
        vec![
            line_id.to_string().into(),
            d_delivered.to_string().into(),
            d_returned.to_string().into(),
            d_cancelled.to_string().into(),
        ],
    ))
    .await?
    .map(|r| line_decode(&r))
    .ok_or_else(|| SalesError::version_conflict("sales_order_lines", line_id))?
}

// ===========================================================================
// sales_order_events
// ===========================================================================

#[allow(clippy::too_many_arguments)]
pub async fn insert_event(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    order_id: &Uuid,
    seq: i64,
    kind: OrderEventKind,
    detail: &serde_json::Value,
    command_id: &Uuid,
    event_id: &Uuid,
) -> Result<(), SalesError> {
    tx.execute(stmt(
        "INSERT INTO sales_order_events (event_id, entity_id, sales_order_id, seq, kind, \
         detail, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6::jsonb,$7::uuid)",
        vec![
            event_id.to_string().into(),
            entity_id.to_string().into(),
            order_id.to_string().into(),
            seq.into(),
            kind.as_str().into(),
            detail.to_string().into(),
            command_id.to_string().into(),
        ],
    ))
    .await?;
    Ok(())
}

// ===========================================================================
// references an order resolves within its entity
// ===========================================================================

/// What the order needs to know about a customer.
pub struct CustomerRef {
    pub active: bool,
    pub is_customer: bool,
    /// The party's credit limit, when it has one.
    pub credit_limit: Option<Decimal>,
}

/// The party within `entity_id`, with whether it is active and carries a live
/// CUSTOMER role. A party of another entity is `None`, as for an unknown id.
pub async fn get_customer(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<Option<CustomerRef>, SalesError> {
    tx.query_one(stmt(
        "SELECT p.status, p.credit_limit::text AS credit_limit, \
                EXISTS (SELECT 1 FROM party_roles r \
                         WHERE r.party_id = p.party_id AND r.role = 'CUSTOMER' \
                           AND r.closed_at IS NULL)::text AS is_customer \
         FROM parties p WHERE p.entity_id = $1::uuid AND p.party_id = $2::uuid",
        vec![entity_id.to_string().into(), party_id.to_string().into()],
    ))
    .await?
    .map(|r| {
        Ok(CustomerRef {
            active: req_str(&r, "status")? == "ACTIVE",
            is_customer: req_str(&r, "is_customer")? == "true",
            credit_limit: opt_dec(&r, "credit_limit")?,
        })
    })
    .transpose()
}

/// What a line needs to know about its catalog item.
pub struct CatalogRef {
    pub active: bool,
    /// The stock item the catalog item links to, if any.
    pub inv_item_id: Option<Uuid>,
}

/// The catalog items of ONE entity: an id of another entity is not returned,
/// so it reads as not found, exactly like an unknown id.
pub async fn catalog_refs(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    catalog_item_ids: &[Uuid],
) -> Result<HashMap<Uuid, CatalogRef>, SalesError> {
    if catalog_item_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let ids: Vec<String> = catalog_item_ids.iter().map(Uuid::to_string).collect();
    tx.query_all(stmt(
        "SELECT catalog_item_id::text AS catalog_item_id, status, inv_item_id::text AS inv_item_id \
         FROM catalog_items WHERE entity_id = $1::uuid AND catalog_item_id = ANY($2::uuid[])",
        vec![entity_id.to_string().into(), ids.into()],
    ))
    .await?
    .iter()
    .map(|r| {
        Ok((
            req_uuid(r, "catalog_item_id")?,
            CatalogRef {
                active: req_str(r, "status")? == "ACTIVE",
                inv_item_id: opt_uuid(r, "inv_item_id")?,
            },
        ))
    })
    .collect()
}

/// Whether `code` names an active tax code.
pub async fn tax_code_active(tx: &DatabaseTransaction, code: &str) -> Result<bool, SalesError> {
    Ok(tx
        .query_one(stmt(
            "SELECT 1 AS one FROM tax_codes WHERE code = $1::varchar AND is_active",
            vec![code.to_string().into()],
        ))
        .await?
        .is_some())
}

// ===========================================================================
// the credit position
// ===========================================================================

/// The customer's open receivable items in `currency`.
pub async fn open_receivables(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    currency: &str,
) -> Result<Decimal, SalesError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(open_amount), 0)::text AS total FROM ar_open_items \
             WHERE entity_id = $1::uuid AND party_id = $2::uuid AND currency = $3 \
               AND lifecycle = 'OPEN'",
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                currency.to_string().into(),
            ],
        ))
        .await?
        .ok_or_else(|| SalesError::dependency("open_receivables_missing"))?;
    req_dec(&row, "total")
}

/// What the customer's other live orders have yet to deliver, at order prices:
/// each line's extension scaled by its outstanding share, rounded to money.
pub async fn outstanding_order_value(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
    except_order: &Uuid,
) -> Result<Decimal, SalesError> {
    let row = tx
        .query_one(stmt(
            "SELECT COALESCE(SUM(round(l.extended_amount * \
                    GREATEST(l.ordered_qty - l.cancelled_qty - (l.delivered_qty - l.returned_qty), 0) \
                    / l.ordered_qty, 4)), 0)::text AS total \
             FROM sales_order_lines l \
             JOIN sales_orders o ON o.sales_order_id = l.sales_order_id \
             WHERE o.entity_id = $1::uuid AND o.party_id = $2::uuid \
               AND o.sales_order_id <> $3::uuid \
               AND o.lifecycle IN ('CONFIRMED','PARTIALLY_DELIVERED','DELIVERED')",
            vec![
                entity_id.to_string().into(),
                party_id.to_string().into(),
                except_order.to_string().into(),
            ],
        ))
        .await?
        .ok_or_else(|| SalesError::dependency("outstanding_orders_missing"))?;
    req_dec(&row, "total")
}
