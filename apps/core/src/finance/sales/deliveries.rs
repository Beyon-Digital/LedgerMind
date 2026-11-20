//! Deliveries and delivery returns, against a sales order or against an issued
//! invoice.
//!
//! A delivery issues the stock of each stock-linked line from one warehouse at
//! the costing method's cost and posts cost of goods sold (DR COGS / CR
//! inventory) dated the delivery date, one movement and one journal per line.
//! A line whose item is not tracked in stock is delivered as quantity only.
//! A delivery against an order draws on the line's reservation where one
//! exists, appends the delivery and its lines, and advances the order's
//! delivered quantities and lifecycle, all in the command's one transaction.
//!
//! A delivery against an invoice is `commercial.document.fulfill` for an invoice
//! with stock-linked lines no sales order sourced ([`record_for_invoice`]): the
//! same movements and journals under `source_kind = 'INVOICE'`, with no
//! reservation and no counters. The invoice's fulfilment row, which the caller
//! holds, is what serialises two deliveries of one invoice.
//!
//! A return is the forward-only correction of a wrong delivery: the goods come
//! back into the warehouse and location they left, at the value they left
//! with (DR inventory / CR COGS), and, for an order, the returned counters rise.
//! A return against an invoice's delivery restocks and reverses cost of goods
//! sold and leaves the invoice's fulfilment alone. Nothing already written is
//! edited. The value a return takes follows [`return_value`], so the sum
//! returned against a delivery line never exceeds what the line issued and
//! equals it exactly when the whole quantity is back.
//!
//! A reservation held at another warehouse or location than the one delivered
//! from refuses the delivery (`reservation_location_mismatch:<seq>`) unless the
//! person chooses to release it in the same action. A reservation smaller than
//! the quantity delivered (part of it was drawn earlier and some of that came
//! back) is released and the line draws on unreserved stock.
//!
//! Lock order: the document (the order header, or the invoice's fulfilment
//! row), an order's lines by `seq`, the entity profile (only when a stock line
//! posts), every stock balance sorted by (item, warehouse, location), the
//! reservations by id, and then the posting bridge for each journal. Every
//! check that can refuse runs before the first write, so a refused command
//! changes nothing.

use std::collections::{HashMap, HashSet};

use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::{DocumentLine, FulfillLineSpec};
use crate::finance::context::{AccountingDate, Quantity};
use crate::finance::inventory::types as inv_types;
use crate::finance::inventory::{
    digest as inv_digest, master, movements, reservations, rows as inv_rows, stock,
};

use super::digest;
use super::error::SalesError;
use super::orders::{self, CounterDelta, CounterKind};
use super::rows;
use super::types::*;

/// What a delivery or a return wrote.
pub struct DeliveryOutcome {
    pub delivery: Delivery,
    pub lines: Vec<DeliveryLine>,
    /// The order the delivery counted against; `None` for an invoice's delivery.
    pub order: Option<SalesOrder>,
    pub order_lines: Vec<SalesLine>,
    /// The journals posted, as (id, number), one per stock line with value.
    pub journals: Vec<(Uuid, String)>,
    /// The reservations released because the delivery drew on other stock.
    pub released: Vec<Uuid>,
    /// `true` when the same command had already written this document.
    pub deduplicated: bool,
}

/// The value a return of `qty` takes from a delivery line that issued `issued`
/// for `total` units, when `returned_qty` units and `returned_value` of value
/// are already back. The return that empties the line takes whatever value is
/// left; any other takes its proportional share, never more than what is left.
/// `None` when the arithmetic overflows.
pub fn return_value(
    issued: Decimal,
    returned_value: Decimal,
    total: Decimal,
    returned_qty: Decimal,
    qty: Decimal,
) -> Option<Decimal> {
    let remaining = issued - returned_value;
    if returned_qty + qty == total {
        return Some(remaining);
    }
    let share = qty
        .checked_mul(issued)?
        .checked_div(total)?
        .round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven);
    Some(share.min(remaining))
}

/// The base quantity of `qty` line units when `delivered_qty` line units left
/// as `delivered_base` base units: the same ratio, exact, never rounded. A
/// return of an invoice's delivery uses it, so the stock that comes back is
/// the stock that left whatever the unit table says now. `None` when the ratio
/// does not give a base quantity of at most eight decimals.
fn proportional_base(
    delivered_base: Decimal,
    delivered_qty: Decimal,
    qty: Decimal,
) -> Option<Decimal> {
    let base = delivered_base
        .checked_mul(qty)?
        .checked_div(delivered_qty)?
        .normalize();
    let exact = base.checked_mul(delivered_qty)? == delivered_base.checked_mul(qty)?;
    (exact && base.scale() <= 8).then_some(base)
}

/// The delivery's reference: the person's own, if it is free, or the next
/// number after the owner's own (`SO-000001-D2`, `INV-2026-7-D1`). `number` is
/// the order number or the invoice number the default is built on.
async fn reference(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    owner_id: &Uuid,
    number: &str,
    kind: DeliveryKind,
    raw: &Option<String>,
) -> Result<String, SalesError> {
    if let Some(given) = orders::trimmed(raw, orders::MAX_REF, "delivery_ref")? {
        if rows::delivery_ref_in_use(tx, entity_id, owner_id, kind, &given).await? {
            return Err(SalesError::idempotency_conflict("sales_deliveries", given));
        }
        return Ok(given);
    }
    let mut nth = rows::count_owner_deliveries(tx, entity_id, owner_id, kind).await?;
    loop {
        nth += 1;
        let candidate = digest::default_delivery_ref(number, kind, nth);
        if !rows::delivery_ref_in_use(tx, entity_id, owner_id, kind, &candidate).await? {
            return Ok(candidate);
        }
    }
}

/// A command that finds its own delivery already written returns it as it
/// stands.
async fn replay(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    delivery: Delivery,
) -> Result<DeliveryOutcome, SalesError> {
    let lines = rows::list_delivery_lines(tx, &delivery.delivery_id).await?;
    let (order, order_lines) = match delivery.sales_order_id {
        Some(order_id) => {
            let order = rows::get_order(tx, entity_id, &order_id)
                .await?
                .ok_or_else(|| SalesError::not_found("sales_orders", order_id))?;
            let order_lines = rows::list_lines(tx, &order_id).await?;
            (Some(order), order_lines)
        }
        None => (None, Vec::new()),
    };
    Ok(DeliveryOutcome {
        delivery,
        lines,
        order,
        order_lines,
        journals: Vec::new(),
        released: Vec::new(),
        deduplicated: true,
    })
}

// ---------------------------------------------------------------------------
// issuing stock: the step a delivery against an order and one against an
// invoice share
// ---------------------------------------------------------------------------

/// How a stock line treats its reservation.
#[derive(Clone, Copy)]
enum Earmark {
    /// No live reservation: the line draws on unreserved stock.
    None,
    /// The reservation covers the line at this site: the issue consumes it.
    Draw(Uuid),
    /// The reservation is released first and the line draws on unreserved
    /// stock: it is at another site (and the person chose to release it) or it
    /// holds less than the line takes. `site` is the reservation's own
    /// (warehouse, location), whose balance the release takes with the rest.
    Release { id: Uuid, site: (Uuid, Uuid) },
}

/// A stock line resolved to its site, base quantity and reservation.
struct StockLine {
    /// Index into the document's planned lines.
    at: usize,
    item_id: Uuid,
    location_id: Uuid,
    /// In the line's unit.
    qty: Decimal,
    uom: Option<String>,
    base_qty: Decimal,
    earmark: Earmark,
    /// The line's place in its document, for refusals.
    seq: i32,
}

/// Where, when and for whom a delivery's stock leaves.
struct IssueScope {
    delivery_id: Uuid,
    party_id: Uuid,
    /// The invoice the delivery belongs to, when it is an invoice's.
    header_id: Option<Uuid>,
    warehouse_id: Uuid,
    date: AccountingDate,
    book_id: Uuid,
    /// The refusal when a movement's base quantity is not the one planned.
    unit_changed: &'static str,
}

/// What one stock line's movement wrote.
struct Issued {
    movement_id: Uuid,
    value: Decimal,
    journal_id: Option<Uuid>,
}

/// What issuing a delivery's stock wrote, one [`Issued`] per stock line in
/// order.
struct IssuedStock {
    source_document_id: Option<Uuid>,
    lines: Vec<Issued>,
    journals: Vec<(Uuid, String)>,
    released: Vec<Uuid>,
}

/// Register the delivery's source document, lock every balance (sorted) and then
/// the reservations (by id), and issue each stock line under its own slot. The
/// caller has resolved every line, so nothing here refuses for a reason it could
/// have seen earlier.
async fn issue_stock(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    scope: &IssueScope,
    lines: &[StockLine],
) -> Result<IssuedStock, SalesError> {
    let entity_id = ctx.entity_id();
    if lines.is_empty() {
        return Ok(IssuedStock {
            source_document_id: None,
            lines: Vec::new(),
            journals: Vec::new(),
            released: Vec::new(),
        });
    }
    // The stock lane's source document for the movements.
    let registered = master::register_source_document(
        tx,
        ctx,
        inv,
        &inv_types::SourceDocumentRegisterSpec {
            kind: inv_types::SourceDocumentKind::SaleOrder,
            external_ref: Some(format!("sales-delivery:{}", scope.delivery_id)),
            party_id: Some(scope.party_id),
            header_id: scope.header_id,
            lines: lines
                .iter()
                .map(|s| inv_types::SourceDocumentLineSpec {
                    item_id: s.item_id,
                    qty: s.qty,
                    uom: s.uom.clone(),
                    unit_cost: None,
                })
                .collect(),
        },
    )
    .await?;
    let source_document = registered.row.source_document_id;

    // Every balance sorted, then the reservations by id, before the first
    // journal.
    let mut keys: Vec<(Uuid, Uuid, Uuid)> = lines
        .iter()
        .map(|s| (s.item_id, scope.warehouse_id, s.location_id))
        .collect();
    keys.extend(lines.iter().filter_map(|s| match s.earmark {
        Earmark::Release {
            site: (warehouse_id, location_id),
            ..
        } => Some((s.item_id, warehouse_id, location_id)),
        _ => None,
    }));
    stock::lock_balances_sorted(tx, &entity_id, &keys).await?;
    let mut reservation_ids: Vec<Uuid> = lines
        .iter()
        .filter_map(|s| match s.earmark {
            Earmark::Draw(id) | Earmark::Release { id, .. } => Some(id),
            Earmark::None => None,
        })
        .collect();
    reservation_ids.sort();
    for id in &reservation_ids {
        inv_rows::get_reservation_for_update(tx, &entity_id, id).await?;
    }

    // The movements, one per stock line, each under its own slot.
    let mut issued = Vec::with_capacity(lines.len());
    let mut journals = Vec::new();
    let mut released = Vec::new();
    for (index, s) in lines.iter().enumerate() {
        let slot =
            u32::try_from(index).map_err(|_| SalesError::dependency("delivery_line_slot"))?;
        let ordinal =
            i32::try_from(index + 1).map_err(|_| SalesError::dependency("delivery_line_slot"))?;
        let draw = match s.earmark {
            Earmark::Draw(id) => Some(id),
            Earmark::Release { id, .. } => {
                reservations::release_at(
                    tx,
                    ctx,
                    inv,
                    &inv_types::ReleaseReservationSpec {
                        reservation_id: id,
                        qty: None,
                    },
                    slot,
                )
                .await?;
                released.push(id);
                None
            }
            Earmark::None => None,
        };
        let out = movements::issue(
            tx,
            ctx,
            inv,
            &inv_types::IssueSpec {
                item_id: s.item_id,
                warehouse_id: scope.warehouse_id,
                location_id: Some(s.location_id),
                qty: s.qty,
                uom: s.uom.clone(),
                reservation_id: draw,
                accounting_date: scope.date,
                book_id: scope.book_id,
                source_document_id: Some(source_document),
                source_line_id: Some(inv_digest::source_line_identity(&source_document, ordinal)),
                is_return: false,
                offset_account_number: None,
                slot: Some(slot),
            },
        )
        .await?;
        if -out.movement.qty_delta != s.base_qty {
            return Err(SalesError::forbidden(format!(
                "{}:{}",
                scope.unit_changed, s.seq
            )));
        }
        issued.push(Issued {
            movement_id: out.movement.movement_id,
            value: -out.movement.value_delta,
            journal_id: out.journal.as_ref().map(|(id, _)| *id),
        });
        journals.extend(out.journal);
    }
    Ok(IssuedStock {
        source_document_id: Some(source_document),
        lines: issued,
        journals,
        released,
    })
}

// ---------------------------------------------------------------------------
// delivering against an order
// ---------------------------------------------------------------------------

/// An order line a delivery names, with the quantity asked for.
struct PlannedLine<'a> {
    line: &'a SalesLine,
    spec: &'a DeliveryLineSpec,
}

/// Resolve the lines a delivery names within the order, refuse a line named
/// twice, a quantity beyond what is outstanding and a location on a line that
/// moves no stock, and put the lines in `seq` order, which fixes their delivery
/// line numbers, movement slots and lock order whatever order the caller gave.
fn plan_lines<'a>(
    order_lines: &'a [SalesLine],
    specs: &'a [DeliveryLineSpec],
) -> Result<Vec<PlannedLine<'a>>, SalesError> {
    let mut seen = HashSet::new();
    let mut planned = Vec::with_capacity(specs.len());
    for spec in specs {
        let line = order_lines
            .iter()
            .find(|l| l.sales_line_id == spec.sales_line_id)
            .ok_or_else(|| SalesError::not_found("sales_order_lines", spec.sales_line_id))?;
        if !seen.insert(line.sales_line_id) {
            return Err(SalesError::forbidden(format!(
                "sales_line_duplicated:{}",
                line.seq
            )));
        }
        orders::check_delta(line, CounterKind::Delivery, spec.qty)?;
        if !line.is_stock() && spec.location_id.is_some() {
            return Err(SalesError::forbidden(format!(
                "location_not_for_plain_line:{}",
                line.seq
            )));
        }
        planned.push(PlannedLine { line, spec });
    }
    planned.sort_by_key(|p| p.line.seq);
    Ok(planned)
}

/// `sales.delivery.record` — deliver part or all of an order's outstanding
/// quantity from one warehouse.
pub async fn record(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &DeliveryRecordSpec,
) -> Result<DeliveryOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    orders::resolve_book(tx, &entity_id, &spec.book_id).await?;
    let delivery_id = digest::delivery_identity(&inv.command_id);
    if let Some(done) = rows::get_delivery(tx, &entity_id, &delivery_id).await? {
        return replay(tx, &entity_id, done).await;
    }

    // Tier 1: the order and its lines.
    let order = orders::locked_order(tx, &entity_id, &spec.sales_order_id).await?;
    if order.book_id != spec.book_id {
        return Err(SalesError::forbidden("book_mismatch"));
    }
    orders::check_lifecycle(&order, CounterKind::Delivery)?;
    if spec.lines.is_empty() {
        return Err(SalesError::forbidden("lines_required"));
    }
    let number = order
        .order_number
        .as_deref()
        .ok_or_else(|| SalesError::dependency("order_number_missing"))?;
    let delivery_ref = reference(
        tx,
        &entity_id,
        &order.sales_order_id,
        number,
        DeliveryKind::Delivery,
        &spec.delivery_ref,
    )
    .await?;
    let order_lines = rows::list_lines_for_update(tx, &order.sales_order_id).await?;
    let planned = plan_lines(&order_lines, &spec.lines)?;

    // Tier 2: the profile, when a stock line will post.
    if planned.iter().any(|p| p.line.is_stock()) {
        stock::lock_profile_for_posting(tx, &entity_id).await?;
    }

    // Resolve every site and reservation before the first write.
    let (_, default_location) =
        stock::resolve_stock_site(tx, &entity_id, &spec.warehouse_id, None).await?;
    let mut stock_lines: Vec<StockLine> = Vec::new();
    for (at, p) in planned.iter().enumerate() {
        let Some(item_id) = p.line.inv_item_id else {
            continue;
        };
        let location_id = match p.spec.location_id {
            None => default_location.location_id,
            Some(id) => {
                stock::resolve_stock_site(tx, &entity_id, &spec.warehouse_id, Some(&id))
                    .await?
                    .1
                    .location_id
            }
        };
        let per_uom = p.line.base_qty_per_uom.unwrap_or(Decimal::ONE);
        let base_qty = orders::base_quantity(p.spec.qty, per_uom).ok_or_else(|| {
            SalesError::forbidden(format!("qty_not_exact_in_base_uom:{}", p.line.seq))
        })?;
        let earmark = match p.line.reservation_id {
            None => Earmark::None,
            Some(rid) => match inv_rows::get_reservation(tx, &entity_id, &rid).await? {
                Some(r)
                    if r.state == inv_types::ReservationState::Active
                        && r.qty_outstanding > Decimal::ZERO =>
                {
                    if r.warehouse_id != spec.warehouse_id || r.location_id != location_id {
                        if !spec.release_reservations {
                            return Err(SalesError::forbidden(format!(
                                "reservation_location_mismatch:{}",
                                p.line.seq
                            )));
                        }
                        Earmark::Release {
                            id: rid,
                            site: (r.warehouse_id, r.location_id),
                        }
                    } else if r.qty_outstanding < base_qty {
                        Earmark::Release {
                            id: rid,
                            site: (r.warehouse_id, r.location_id),
                        }
                    } else {
                        Earmark::Draw(rid)
                    }
                }
                _ => Earmark::None,
            },
        };
        stock_lines.push(StockLine {
            at,
            item_id,
            location_id,
            qty: p.spec.qty,
            uom: p.line.uom_code.clone(),
            base_qty,
            earmark,
            seq: p.line.seq,
        });
    }

    // Tiers 3 to 5: the stock moves.
    let issued = issue_stock(
        tx,
        ctx,
        inv,
        &IssueScope {
            delivery_id,
            party_id: order.party_id,
            header_id: None,
            warehouse_id: spec.warehouse_id,
            date: spec.delivery_date,
            book_id: spec.book_id,
            unit_changed: "unit_changed_since_order",
        },
        &stock_lines,
    )
    .await?;
    let movement_of: HashMap<usize, &Issued> = stock_lines
        .iter()
        .zip(&issued.lines)
        .map(|(s, i)| (s.at, i))
        .collect();

    // The delivery and its lines.
    let delivery = Delivery {
        delivery_id,
        entity_id,
        source_kind: "SALES_ORDER".to_string(),
        sales_order_id: Some(order.sales_order_id),
        header_id: None,
        doc_kind: DeliveryKind::Delivery,
        returns_delivery_id: None,
        delivery_ref,
        delivery_date: spec.delivery_date,
        warehouse_id: spec.warehouse_id,
        book_id: spec.book_id,
        source_document_id: issued.source_document_id,
        created_command_id: inv.command_id,
    };
    rows::insert_delivery(tx, &delivery).await?;
    let mut lines = Vec::with_capacity(planned.len());
    for (at, p) in planned.iter().enumerate() {
        let seq = i32::try_from(at + 1).map_err(|_| SalesError::dependency("delivery_seq"))?;
        let stock_line = stock_lines.iter().find(|s| s.at == at);
        let moved = movement_of.get(&at);
        let line = DeliveryLine {
            delivery_line_id: digest::delivery_line_identity(&delivery_id, seq),
            entity_id,
            delivery_id,
            seq,
            sales_line_id: Some(p.line.sales_line_id),
            document_line_id: None,
            inv_item_id: stock_line.map(|s| s.item_id),
            location_id: stock_line.map(|s| s.location_id),
            qty: p.spec.qty,
            base_qty: stock_line.map(|s| s.base_qty),
            value: moved.map(|m| m.value),
            movement_id: moved.map(|m| m.movement_id),
            journal_id: moved.and_then(|m| m.journal_id),
            returns_delivery_line_id: None,
        };
        rows::insert_delivery_line(tx, &line).await?;
        lines.push(line);
    }

    // The order's counters and lifecycle.
    let deltas: Vec<CounterDelta> = planned
        .iter()
        .map(|p| CounterDelta {
            sales_line_id: p.line.sales_line_id,
            qty: p.spec.qty,
        })
        .collect();
    let (order, order_lines) = orders::apply_counters(
        tx,
        &entity_id,
        &order,
        CounterKind::Delivery,
        &deltas,
        &inv.command_id,
    )
    .await?;
    Ok(DeliveryOutcome {
        delivery,
        lines,
        order: Some(order),
        order_lines,
        journals: issued.journals,
        released: issued.released,
        deduplicated: false,
    })
}

// ---------------------------------------------------------------------------
// delivering against an invoice
// ---------------------------------------------------------------------------

/// Resolve the invoice lines a fulfil call names among the invoice's stock
/// lines, refuse a line named twice or a quantity beyond what is left to
/// deliver (gross of returns), and put the lines in line order, which fixes
/// their delivery line numbers and movement slots whatever order the caller
/// gave. A line that is not a stock line of this invoice reads as unknown.
pub fn plan_invoice_delivery(
    stock: &[InvoiceStockLine],
    specs: &[FulfillLineSpec],
) -> Result<Vec<PlannedInvoiceLine>, SalesError> {
    let mut seen = HashSet::new();
    let mut planned = Vec::with_capacity(specs.len());
    for spec in specs {
        let line = stock
            .iter()
            .find(|l| l.line_id == spec.line_id)
            .ok_or_else(|| SalesError::not_found("commercial_lines_v2", spec.line_id))?;
        if !seen.insert(line.line_id) {
            return Err(SalesError::forbidden(format!(
                "fulfil_line_duplicated:{}",
                line.ordinal
            )));
        }
        Quantity::new(spec.qty)?;
        if spec.qty <= Decimal::ZERO {
            return Err(SalesError::forbidden(format!(
                "qty_not_positive:{}",
                line.ordinal
            )));
        }
        let remaining = line.remaining();
        if spec.qty > remaining {
            return Err(SalesError::insufficient_residual(format!(
                "delivery_exceeds_invoiced:{}:{remaining}:{}",
                line.ordinal, spec.qty
            )));
        }
        planned.push(PlannedInvoiceLine {
            line: line.clone(),
            qty: spec.qty,
        });
    }
    planned.sort_by_key(|p| p.line.ordinal);
    Ok(planned)
}

/// Per stock line of the invoice, in line order: (invoiced quantity, delivered
/// quantity gross of returns) once the planned lines are delivered. The
/// fulfilment state and its quantity derive from this alone.
pub fn invoice_progress(
    stock: &[InvoiceStockLine],
    planned: &[PlannedInvoiceLine],
) -> Vec<(Decimal, Decimal)> {
    stock
        .iter()
        .map(|l| {
            let now = planned
                .iter()
                .find(|p| p.line.line_id == l.line_id)
                .map_or(Decimal::ZERO, |p| p.qty);
            (l.quantity, l.delivered + now)
        })
        .collect()
}

/// `commercial.document.fulfill` for an invoice with stock lines: issue the
/// planned lines from the warehouse, post cost of goods sold and write the
/// delivery under `source_kind = 'INVOICE'`. The caller holds the invoice's
/// fulfilment row (the first lock), has checked authority and planned the
/// lines with [`plan_invoice_delivery`], and derives and writes the fulfilment
/// state afterwards.
pub async fn record_for_invoice(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &InvoiceDeliverySpec,
    planned: &[PlannedInvoiceLine],
) -> Result<DeliveryOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    if planned.is_empty() {
        return Err(SalesError::forbidden("lines_required"));
    }
    orders::resolve_book(tx, &entity_id, &spec.book_id).await?;
    let delivery_id = digest::delivery_identity(&inv.command_id);
    let delivery_ref = reference(
        tx,
        &entity_id,
        &spec.header_id,
        &spec.document_number,
        DeliveryKind::Delivery,
        &None,
    )
    .await?;

    // Tier 2: the profile; every planned line posts.
    stock::lock_profile_for_posting(tx, &entity_id).await?;

    // Resolve the site and every line's base quantity before the first write.
    let (_, location) = stock::resolve_stock_site(
        tx,
        &entity_id,
        &spec.warehouse_id,
        spec.location_id.as_ref(),
    )
    .await?;
    let mut stock_lines: Vec<StockLine> = Vec::with_capacity(planned.len());
    for (at, p) in planned.iter().enumerate() {
        let item = stock::resolve_item(tx, &entity_id, &p.line.inv_item_id).await?;
        let per_uom = match &p.line.uom_code {
            None => Decimal::ONE,
            Some(uom) => inv_rows::uom_per_base(tx, &item, &stock::normalize_uom(uom))
                .await?
                .ok_or_else(|| {
                    SalesError::forbidden(format!("uom_not_convertible:{}", p.line.ordinal))
                })?,
        };
        let base_qty = orders::base_quantity(p.qty, per_uom).ok_or_else(|| {
            SalesError::forbidden(format!("qty_not_exact_in_base_uom:{}", p.line.ordinal))
        })?;
        stock_lines.push(StockLine {
            at,
            item_id: item.item_id,
            location_id: location.location_id,
            qty: p.qty,
            uom: p.line.uom_code.clone(),
            base_qty,
            earmark: Earmark::None,
            seq: p.line.ordinal,
        });
    }

    // Tiers 3 to 5: the stock moves.
    let issued = issue_stock(
        tx,
        ctx,
        inv,
        &IssueScope {
            delivery_id,
            party_id: spec.party_id,
            header_id: Some(spec.header_id),
            warehouse_id: spec.warehouse_id,
            date: spec.delivery_date,
            book_id: spec.book_id,
            unit_changed: "unit_changed_since_invoice",
        },
        &stock_lines,
    )
    .await?;

    // The delivery and its lines.
    let delivery = Delivery {
        delivery_id,
        entity_id,
        source_kind: "INVOICE".to_string(),
        sales_order_id: None,
        header_id: Some(spec.header_id),
        doc_kind: DeliveryKind::Delivery,
        returns_delivery_id: None,
        delivery_ref,
        delivery_date: spec.delivery_date,
        warehouse_id: spec.warehouse_id,
        book_id: spec.book_id,
        source_document_id: issued.source_document_id,
        created_command_id: inv.command_id,
    };
    rows::insert_delivery(tx, &delivery).await?;
    let mut lines = Vec::with_capacity(planned.len());
    for ((p, s), moved) in planned.iter().zip(&stock_lines).zip(&issued.lines) {
        let seq = i32::try_from(s.at + 1).map_err(|_| SalesError::dependency("delivery_seq"))?;
        let line = DeliveryLine {
            delivery_line_id: digest::delivery_line_identity(&delivery_id, seq),
            entity_id,
            delivery_id,
            seq,
            sales_line_id: None,
            document_line_id: Some(p.line.line_id),
            inv_item_id: Some(s.item_id),
            location_id: Some(s.location_id),
            qty: p.qty,
            base_qty: Some(s.base_qty),
            value: Some(moved.value),
            movement_id: Some(moved.movement_id),
            journal_id: moved.journal_id,
            returns_delivery_line_id: None,
        };
        rows::insert_delivery_line(tx, &line).await?;
        lines.push(line);
    }
    Ok(DeliveryOutcome {
        delivery,
        lines,
        order: None,
        order_lines: Vec::new(),
        journals: issued.journals,
        released: issued.released,
        deduplicated: false,
    })
}

// ---------------------------------------------------------------------------
// returning
// ---------------------------------------------------------------------------

/// The document a delivery belongs to, locked, with what a return of it is
/// measured against.
enum Basis {
    Order {
        order: Box<SalesOrder>,
        lines: Vec<SalesLine>,
    },
    Invoice {
        header_id: Uuid,
        party_id: Uuid,
        number: String,
        lines: Vec<DocumentLine>,
    },
}

impl Basis {
    fn party_id(&self) -> Uuid {
        match self {
            Self::Order { order, .. } => order.party_id,
            Self::Invoice { party_id, .. } => *party_id,
        }
    }

    fn owner_id(&self) -> Uuid {
        match self {
            Self::Order { order, .. } => order.sales_order_id,
            Self::Invoice { header_id, .. } => *header_id,
        }
    }

    fn number(&self) -> Result<&str, SalesError> {
        match self {
            Self::Order { order, .. } => order
                .order_number
                .as_deref()
                .ok_or_else(|| SalesError::dependency("order_number_missing")),
            Self::Invoice { number, .. } => Ok(number),
        }
    }

    fn unit_changed(&self) -> &'static str {
        match self {
            Self::Order { .. } => "unit_changed_since_order",
            Self::Invoice { .. } => "unit_changed_since_invoice",
        }
    }
}

/// Take the first lock of a return, the delivery's document, and read what its
/// lines are measured against: an order's header and then its lines by `seq`
/// (and its lifecycle must allow a return), or an invoice's fulfilment row
/// (which a return holds but does not change) and its lines.
async fn lock_basis(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    original: &Delivery,
    book_id: &Uuid,
) -> Result<Basis, SalesError> {
    match (original.sales_order_id, original.header_id) {
        (Some(order_id), _) => {
            let order = orders::locked_order(tx, entity_id, &order_id).await?;
            if order.book_id != *book_id {
                return Err(SalesError::forbidden("book_mismatch"));
            }
            orders::check_lifecycle(&order, CounterKind::Return)?;
            let lines = rows::list_lines_for_update(tx, &order.sales_order_id).await?;
            Ok(Basis::Order {
                order: Box::new(order),
                lines,
            })
        }
        (None, Some(header_id)) => {
            if original.book_id != *book_id {
                return Err(SalesError::forbidden("book_mismatch"));
            }
            doc_rows::get_fulfillment_for_update(tx, entity_id, &header_id)
                .await?
                .ok_or_else(|| SalesError::dependency("fulfillment_missing"))?;
            let header = doc_rows::get_header(tx, entity_id, &header_id)
                .await?
                .ok_or_else(|| SalesError::not_found("commercial_headers_v2", header_id))?;
            let party_id = header
                .party_id
                .ok_or_else(|| SalesError::dependency("invoice_without_party"))?;
            let number = header
                .document_number
                .ok_or_else(|| SalesError::dependency("invoice_without_number"))?;
            let lines = doc_rows::list_lines(tx, &header_id).await?;
            Ok(Basis::Invoice {
                header_id,
                party_id,
                number,
                lines,
            })
        }
        (None, None) => Err(SalesError::dependency("delivery_without_source")),
    }
}

/// A delivery line brought back: the line, its place in the document, how much
/// of it earlier returns took, and the quantity now.
struct PlannedReturn<'a> {
    original: &'a DeliveryLine,
    /// The order line it fills, for an order's delivery.
    order_line: Option<&'a SalesLine>,
    /// The line's place in its document, for refusals.
    seq: i32,
    uom: Option<String>,
    qty: Decimal,
    returned_qty: Decimal,
    returned_value: Decimal,
}

/// A returned stock line resolved to the site it left and the value it takes
/// back.
struct ReturnStock {
    /// Index into the planned returns.
    at: usize,
    item_id: Uuid,
    warehouse_id: Uuid,
    location_id: Uuid,
    base_qty: Decimal,
    value: Decimal,
    cogs_account: String,
}

/// `sales.delivery.return` — take part or all of a delivery back.
pub async fn return_goods(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &DeliveryReturnSpec,
) -> Result<DeliveryOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    orders::resolve_book(tx, &entity_id, &spec.book_id).await?;
    let return_id = digest::delivery_identity(&inv.command_id);
    if let Some(done) = rows::get_delivery(tx, &entity_id, &return_id).await? {
        return replay(tx, &entity_id, done).await;
    }
    let original = rows::get_delivery(tx, &entity_id, &spec.delivery_id)
        .await?
        .ok_or_else(|| SalesError::not_found("sales_deliveries", spec.delivery_id))?;
    if original.doc_kind != DeliveryKind::Delivery {
        return Err(SalesError::forbidden("delivery_is_a_return"));
    }

    // Tier 1: the document the delivery belongs to.
    let basis = lock_basis(tx, &entity_id, &original, &spec.book_id).await?;
    if spec.lines.is_empty() {
        return Err(SalesError::forbidden("lines_required"));
    }
    let delivery_ref = reference(
        tx,
        &entity_id,
        &basis.owner_id(),
        basis.number()?,
        DeliveryKind::Return,
        &spec.delivery_ref,
    )
    .await?;
    let original_lines = rows::list_delivery_lines(tx, &original.delivery_id).await?;
    let ids: Vec<Uuid> = original_lines.iter().map(|l| l.delivery_line_id).collect();
    let totals = rows::returned_totals(tx, &entity_id, &ids).await?;

    let mut seen = HashSet::new();
    let mut planned: Vec<PlannedReturn> = Vec::with_capacity(spec.lines.len());
    for s in &spec.lines {
        let original_line = original_lines
            .iter()
            .find(|l| l.delivery_line_id == s.delivery_line_id)
            .ok_or_else(|| SalesError::not_found("sales_delivery_lines", s.delivery_line_id))?;
        let (order_line, seq, uom) = match &basis {
            Basis::Order { lines, .. } => {
                let order_line = original_line
                    .sales_line_id
                    .and_then(|id| lines.iter().find(|l| l.sales_line_id == id))
                    .ok_or_else(|| SalesError::dependency("delivery_line_without_order_line"))?;
                (
                    Some(order_line),
                    order_line.seq,
                    order_line.uom_code.clone(),
                )
            }
            Basis::Invoice { lines, .. } => {
                let line = original_line
                    .document_line_id
                    .and_then(|id| lines.iter().find(|l| l.line_id == id))
                    .ok_or_else(|| SalesError::dependency("delivery_line_without_document_line"))?;
                (None, line.ordinal, line.uom_code.clone())
            }
        };
        if !seen.insert(original_line.delivery_line_id) {
            return Err(SalesError::forbidden(format!(
                "delivery_line_duplicated:{}",
                original_line.seq
            )));
        }
        match order_line {
            Some(line) => {
                orders::check_delta(line, CounterKind::Return, s.qty)?;
            }
            None => {
                Quantity::new(s.qty)?;
                if s.qty <= Decimal::ZERO {
                    return Err(SalesError::forbidden(format!("qty_not_positive:{seq}")));
                }
            }
        }
        let (returned_qty, returned_value) = totals
            .get(&original_line.delivery_line_id)
            .copied()
            .unwrap_or((Decimal::ZERO, Decimal::ZERO));
        let remaining = original_line.qty - returned_qty;
        if s.qty > remaining {
            return Err(SalesError::insufficient_residual(format!(
                "return_exceeds_delivered:{seq}:{remaining}:{}",
                s.qty
            )));
        }
        planned.push(PlannedReturn {
            original: original_line,
            order_line,
            seq,
            uom,
            qty: s.qty,
            returned_qty,
            returned_value,
        });
    }
    planned.sort_by_key(|p| p.original.seq);

    // Tier 2: the profile, when a stock line will post.
    if planned.iter().any(|p| p.original.movement_id.is_some()) {
        stock::lock_profile_for_posting(tx, &entity_id).await?;
    }

    // Resolve every site and value before the first write.
    let mut stock_lines: Vec<ReturnStock> = Vec::new();
    for (at, p) in planned.iter().enumerate() {
        let Some(movement_id) = p.original.movement_id else {
            continue;
        };
        let issued = p
            .original
            .value
            .ok_or_else(|| SalesError::dependency("delivery_line_value_missing"))?;
        let left = inv_rows::get_movement(tx, &entity_id, &movement_id)
            .await?
            .ok_or_else(|| SalesError::not_found("inv_stock_movements", movement_id))?;
        let (_, location) =
            stock::resolve_stock_site(tx, &entity_id, &left.warehouse_id, Some(&left.location_id))
                .await?;
        let item = stock::resolve_item(tx, &entity_id, &left.item_id).await?;
        let cogs_account = inv_rows::account_number_of(tx, &item.cogs_account_id)
            .await?
            .ok_or_else(|| {
                SalesError::dependency(format!("account_missing:{}", item.cogs_account_id))
            })?;
        let base_qty = match p.order_line {
            Some(line) => {
                orders::base_quantity(p.qty, line.base_qty_per_uom.unwrap_or(Decimal::ONE))
            }
            None => {
                let delivered_base = p
                    .original
                    .base_qty
                    .ok_or_else(|| SalesError::dependency("delivery_line_base_qty_missing"))?;
                proportional_base(delivered_base, p.original.qty, p.qty)
            }
        }
        .ok_or_else(|| SalesError::forbidden(format!("qty_not_exact_in_base_uom:{}", p.seq)))?;
        let value = return_value(
            issued,
            p.returned_value,
            p.original.qty,
            p.returned_qty,
            p.qty,
        )
        .ok_or_else(|| {
            SalesError::forbidden(format!("return_value_overflow:{}", p.original.seq))
        })?;
        stock_lines.push(ReturnStock {
            at,
            item_id: left.item_id,
            warehouse_id: left.warehouse_id,
            location_id: location.location_id,
            base_qty,
            value,
            cogs_account,
        });
    }

    let source_document_id = if stock_lines.is_empty() {
        None
    } else {
        let registered = master::register_source_document(
            tx,
            ctx,
            inv,
            &inv_types::SourceDocumentRegisterSpec {
                kind: inv_types::SourceDocumentKind::CustomerReturn,
                external_ref: Some(format!("sales-return:{return_id}")),
                party_id: Some(basis.party_id()),
                header_id: original.header_id,
                lines: stock_lines
                    .iter()
                    .map(|s| inv_types::SourceDocumentLineSpec {
                        item_id: s.item_id,
                        qty: planned[s.at].qty,
                        uom: planned[s.at].uom.clone(),
                        unit_cost: None,
                    })
                    .collect(),
            },
        )
        .await?;
        Some(registered.row.source_document_id)
    };

    // Tier 3: every balance, sorted, before the first journal.
    let keys: Vec<(Uuid, Uuid, Uuid)> = stock_lines
        .iter()
        .map(|s| (s.item_id, s.warehouse_id, s.location_id))
        .collect();
    stock::lock_balances_sorted(tx, &entity_id, &keys).await?;

    // The movements: stock comes back at the value it left with.
    let mut journals = Vec::new();
    let mut movement_of: HashMap<usize, (Uuid, Option<Uuid>)> = HashMap::new();
    for (index, s) in stock_lines.iter().enumerate() {
        let p = &planned[s.at];
        let slot =
            u32::try_from(index).map_err(|_| SalesError::dependency("delivery_line_slot"))?;
        let ordinal =
            i32::try_from(index + 1).map_err(|_| SalesError::dependency("delivery_line_slot"))?;
        let source_document =
            source_document_id.ok_or_else(|| SalesError::dependency("source_document_missing"))?;
        let movement_id = p
            .original
            .movement_id
            .ok_or_else(|| SalesError::dependency("return_line_without_movement"))?;
        let unit_cost = s
            .value
            .checked_div(p.qty)
            .ok_or_else(|| {
                SalesError::forbidden(format!("return_value_overflow:{}", p.original.seq))
            })?
            .round_dp_with_strategy(8, RoundingStrategy::MidpointNearestEven);
        let out = movements::receipt(
            tx,
            ctx,
            inv,
            &inv_types::ReceiptSpec {
                item_id: s.item_id,
                warehouse_id: s.warehouse_id,
                location_id: Some(s.location_id),
                qty: p.qty,
                uom: p.uom.clone(),
                unit_cost,
                offset_account_number: s.cogs_account.clone(),
                accounting_date: spec.return_date,
                book_id: spec.book_id,
                source_document_id: Some(source_document),
                source_line_id: Some(inv_digest::source_line_identity(&source_document, ordinal)),
                is_return: true,
                exact_value: Some(s.value),
                source_movement_id: Some(movement_id),
                slot: Some(slot),
            },
        )
        .await?;
        if out.movement.qty_delta != s.base_qty || out.movement.value_delta != s.value {
            return Err(SalesError::forbidden(format!(
                "{}:{}",
                basis.unit_changed(),
                p.seq
            )));
        }
        movement_of.insert(
            s.at,
            (
                out.movement.movement_id,
                out.journal.as_ref().map(|(id, _)| *id),
            ),
        );
        journals.extend(out.journal);
    }

    // The return and its lines.
    let delivery = Delivery {
        delivery_id: return_id,
        entity_id,
        source_kind: original.source_kind.clone(),
        sales_order_id: original.sales_order_id,
        header_id: original.header_id,
        doc_kind: DeliveryKind::Return,
        returns_delivery_id: Some(original.delivery_id),
        delivery_ref,
        delivery_date: spec.return_date,
        warehouse_id: original.warehouse_id,
        book_id: spec.book_id,
        source_document_id,
        created_command_id: inv.command_id,
    };
    rows::insert_delivery(tx, &delivery).await?;
    let mut lines = Vec::with_capacity(planned.len());
    for (at, p) in planned.iter().enumerate() {
        let seq = i32::try_from(at + 1).map_err(|_| SalesError::dependency("delivery_seq"))?;
        let stock_line = stock_lines.iter().find(|s| s.at == at);
        let moved = movement_of.get(&at);
        let line = DeliveryLine {
            delivery_line_id: digest::delivery_line_identity(&return_id, seq),
            entity_id,
            delivery_id: return_id,
            seq,
            sales_line_id: p.order_line.map(|l| l.sales_line_id),
            document_line_id: p.original.document_line_id,
            inv_item_id: stock_line.map(|s| s.item_id),
            location_id: stock_line.map(|s| s.location_id),
            qty: p.qty,
            base_qty: stock_line.map(|s| s.base_qty),
            value: stock_line.map(|s| s.value),
            movement_id: moved.map(|(id, _)| *id),
            journal_id: moved.and_then(|(_, journal)| *journal),
            returns_delivery_line_id: Some(p.original.delivery_line_id),
        };
        rows::insert_delivery_line(tx, &line).await?;
        lines.push(line);
    }

    // An order's returned counters rise; an invoice's fulfilment is left as it
    // is.
    let (order, order_lines) = match &basis {
        Basis::Order { order, .. } => {
            let deltas: Vec<CounterDelta> = planned
                .iter()
                .filter_map(|p| {
                    p.order_line.map(|line| CounterDelta {
                        sales_line_id: line.sales_line_id,
                        qty: p.qty,
                    })
                })
                .collect();
            let (order, order_lines) = orders::apply_counters(
                tx,
                &entity_id,
                order,
                CounterKind::Return,
                &deltas,
                &inv.command_id,
            )
            .await?;
            (Some(order), order_lines)
        }
        Basis::Invoice { .. } => (None, Vec::new()),
    };
    Ok(DeliveryOutcome {
        delivery,
        lines,
        order,
        order_lines,
        journals,
        released: Vec::new(),
        deduplicated: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    #[test]
    fn a_partial_return_takes_its_share_and_the_last_takes_the_rest() {
        // 3 units issued for 10.00: a third is 3.3333, and the last unit takes
        // whatever is left so the line's value comes back exactly.
        let first = return_value(d("10"), d("0"), d("3"), d("0"), d("1")).unwrap();
        assert_eq!(first, d("3.3333"));
        let second = return_value(d("10"), first, d("3"), d("1"), d("1")).unwrap();
        assert_eq!(second, d("3.3333"));
        let last = return_value(d("10"), first + second, d("3"), d("2"), d("1")).unwrap();
        assert_eq!(last, d("3.3334"));
        assert_eq!(first + second + last, d("10"));
    }

    #[test]
    fn a_return_never_takes_more_than_is_left() {
        // Earlier returns rounded up; the share would pass what is left.
        let v = return_value(d("1"), d("0.9999"), d("3"), d("2"), d("0.5")).unwrap();
        assert_eq!(v, d("0.0001"));
        // Returning the whole line at once takes the whole value.
        assert_eq!(
            return_value(d("12.3456"), d("0"), d("4"), d("0"), d("4")),
            Some(d("12.3456"))
        );
    }

    #[test]
    fn overflow_is_reported_not_wrapped() {
        let huge = Decimal::MAX;
        assert_eq!(return_value(huge, d("0"), d("2"), d("0"), d("1.5")), None);
    }

    #[test]
    fn a_return_of_an_invoice_delivery_brings_back_the_base_quantity_that_left() {
        // 2 boxes of 12 left as 24 units: one box is 12 units.
        assert_eq!(proportional_base(d("24"), d("2"), d("1")), Some(d("12")));
        // The whole line is the whole base quantity.
        assert_eq!(proportional_base(d("24"), d("2"), d("2")), Some(d("24")));
        // A third of 10 units has no exact base quantity.
        assert_eq!(proportional_base(d("10"), d("3"), d("1")), None);
        // Nine decimals of base quantity is not exact in eight.
        assert_eq!(proportional_base(d("1"), d("1000000000"), d("1")), None);
    }

    fn stock_line(ordinal: i32, quantity: &str, delivered: &str) -> InvoiceStockLine {
        InvoiceStockLine {
            line_id: Uuid::from_u128(u128::try_from(ordinal).unwrap()),
            ordinal,
            quantity: d(quantity),
            uom_code: None,
            inv_item_id: Uuid::from_u128(99),
            delivered: d(delivered),
        }
    }

    fn ask(line: &InvoiceStockLine, qty: &str) -> FulfillLineSpec {
        FulfillLineSpec {
            line_id: line.line_id,
            qty: d(qty),
        }
    }

    #[test]
    fn a_fulfil_plan_is_in_line_order_and_within_what_is_left() {
        let (a, b) = (stock_line(1, "5", "2"), stock_line(2, "4", "0"));
        let stock = vec![a.clone(), b.clone()];
        let planned = plan_invoice_delivery(&stock, &[ask(&b, "4"), ask(&a, "3")]).unwrap();
        let order: Vec<i32> = planned.iter().map(|p| p.line.ordinal).collect();
        assert_eq!(order, vec![1, 2]);
        assert_eq!(
            invoice_progress(&stock, &planned),
            vec![(d("5"), d("5")), (d("4"), d("4"))]
        );
    }

    #[test]
    fn a_fulfil_plan_refuses_over_delivery_duplicates_and_strangers() {
        let a = stock_line(1, "5", "2");
        let stock = vec![a.clone()];
        let over = plan_invoice_delivery(&stock, &[ask(&a, "3.5")]).unwrap_err();
        assert_eq!(over.reason(), "delivery_exceeds_invoiced:1:3:3.5");
        let twice = plan_invoice_delivery(&stock, &[ask(&a, "1"), ask(&a, "1")]).unwrap_err();
        assert_eq!(twice.reason(), "fulfil_line_duplicated:1");
        let zero = plan_invoice_delivery(&stock, &[ask(&a, "0")]).unwrap_err();
        assert_eq!(zero.reason(), "qty_not_positive:1");
        let stranger = FulfillLineSpec {
            line_id: Uuid::from_u128(7),
            qty: d("1"),
        };
        let unknown = plan_invoice_delivery(&stock, &[stranger]).unwrap_err();
        assert_eq!(unknown.code(), "RESOURCE_NOT_FOUND");
    }
}
