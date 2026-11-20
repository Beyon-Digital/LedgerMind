//! Deliveries and delivery returns against a sales order.
//!
//! A delivery issues the stock of each stock-linked line from one warehouse at
//! the costing method's cost and posts cost of goods sold (DR COGS / CR
//! inventory) dated the delivery date, one movement and one journal per line.
//! A line whose item is not tracked in stock is delivered as quantity only.
//! The delivery draws on the line's reservation where one exists, appends the
//! delivery and its lines, and advances the order's delivered quantities and
//! lifecycle, all in the command's one transaction.
//!
//! A return is the forward-only correction of a wrong delivery: the goods come
//! back into the warehouse and location they left, at the value they left
//! with (DR inventory / CR COGS), and the returned counters rise. Nothing
//! already written is edited. The value a return takes follows [`return_value`],
//! so the sum returned against a delivery line never exceeds what the line
//! issued and equals it exactly when the whole quantity is back.
//!
//! A reservation held at another warehouse or location than the one delivered
//! from refuses the delivery (`reservation_location_mismatch:<seq>`) unless the
//! person chooses to release it in the same action. A reservation smaller than
//! the quantity delivered (part of it was drawn earlier and some of that came
//! back) is released and the line draws on unreserved stock.
//!
//! Lock order: the order header, its lines by `seq`, the entity profile (only
//! when a stock line posts), every stock balance sorted by (item, warehouse,
//! location), the reservations by id, and then the posting bridge for each
//! journal. Every check that can refuse runs before the first write, so a
//! refused command changes nothing.

use std::collections::{HashMap, HashSet};

use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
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
    pub order: SalesOrder,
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

/// The delivery's reference: the person's own, if it is free, or the next
/// number after the order's own (`SO-000001-D2`).
async fn reference(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    order: &SalesOrder,
    kind: DeliveryKind,
    raw: &Option<String>,
) -> Result<String, SalesError> {
    if let Some(given) = orders::trimmed(raw, orders::MAX_REF, "delivery_ref")? {
        if rows::delivery_ref_in_use(tx, entity_id, &order.sales_order_id, kind, &given).await? {
            return Err(SalesError::idempotency_conflict("sales_deliveries", given));
        }
        return Ok(given);
    }
    let number = order
        .order_number
        .as_deref()
        .ok_or_else(|| SalesError::dependency("order_number_missing"))?;
    let mut nth = rows::count_order_deliveries(tx, entity_id, &order.sales_order_id, kind).await?;
    loop {
        nth += 1;
        let candidate = digest::default_delivery_ref(number, kind, nth);
        if !rows::delivery_ref_in_use(tx, entity_id, &order.sales_order_id, kind, &candidate)
            .await?
        {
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
    let order_id = delivery
        .sales_order_id
        .ok_or_else(|| SalesError::dependency("delivery_without_order"))?;
    let order = rows::get_order(tx, entity_id, &order_id)
        .await?
        .ok_or_else(|| SalesError::not_found("sales_orders", order_id))?;
    let lines = rows::list_delivery_lines(tx, &delivery.delivery_id).await?;
    let order_lines = rows::list_lines(tx, &order_id).await?;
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
// delivering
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

/// How a stock line treats its reservation.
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
    /// Index into the planned lines.
    at: usize,
    item_id: Uuid,
    location_id: Uuid,
    base_qty: Decimal,
    earmark: Earmark,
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
    let delivery_ref = reference(
        tx,
        &entity_id,
        &order,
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
            base_qty,
            earmark,
        });
    }

    // The stock lane's source document for the movements.
    let source_document_id = if stock_lines.is_empty() {
        None
    } else {
        let registered = master::register_source_document(
            tx,
            ctx,
            inv,
            &inv_types::SourceDocumentRegisterSpec {
                kind: inv_types::SourceDocumentKind::SaleOrder,
                external_ref: Some(format!("sales-delivery:{delivery_id}")),
                party_id: Some(order.party_id),
                header_id: None,
                lines: stock_lines
                    .iter()
                    .map(|s| {
                        let line = planned[s.at].line;
                        inv_types::SourceDocumentLineSpec {
                            item_id: s.item_id,
                            qty: planned[s.at].spec.qty,
                            uom: line.uom_code.clone(),
                            unit_cost: None,
                        }
                    })
                    .collect(),
            },
        )
        .await?;
        Some(registered.row.source_document_id)
    };

    // Tier 3 and 4: every balance sorted, then the reservations by id, before
    // the first journal.
    let mut keys: Vec<(Uuid, Uuid, Uuid)> = stock_lines
        .iter()
        .map(|s| (s.item_id, spec.warehouse_id, s.location_id))
        .collect();
    keys.extend(stock_lines.iter().filter_map(|s| match s.earmark {
        Earmark::Release {
            site: (warehouse_id, location_id),
            ..
        } => Some((s.item_id, warehouse_id, location_id)),
        _ => None,
    }));
    stock::lock_balances_sorted(tx, &entity_id, &keys).await?;
    let mut reservation_ids: Vec<Uuid> = stock_lines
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
    let mut journals = Vec::new();
    let mut released = Vec::new();
    let mut movement_of: HashMap<usize, (Uuid, Decimal, Option<Uuid>)> = HashMap::new();
    for (index, s) in stock_lines.iter().enumerate() {
        let p = &planned[s.at];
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
        let source_document =
            source_document_id.ok_or_else(|| SalesError::dependency("source_document_missing"))?;
        let out = movements::issue(
            tx,
            ctx,
            inv,
            &inv_types::IssueSpec {
                item_id: s.item_id,
                warehouse_id: spec.warehouse_id,
                location_id: Some(s.location_id),
                qty: p.spec.qty,
                uom: p.line.uom_code.clone(),
                reservation_id: draw,
                accounting_date: spec.delivery_date,
                book_id: spec.book_id,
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
                "unit_changed_since_order:{}",
                p.line.seq
            )));
        }
        movement_of.insert(
            s.at,
            (
                out.movement.movement_id,
                -out.movement.value_delta,
                out.journal.as_ref().map(|(id, _)| *id),
            ),
        );
        journals.extend(out.journal);
    }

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
            value: moved.map(|(_, value, _)| *value),
            movement_id: moved.map(|(id, _, _)| *id),
            journal_id: moved.and_then(|(_, _, journal)| *journal),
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
        order,
        order_lines,
        journals,
        released,
        deduplicated: false,
    })
}

// ---------------------------------------------------------------------------
// returning
// ---------------------------------------------------------------------------

/// A delivery line brought back: the line, the order line it fills, how much of
/// it earlier returns took, and the quantity now.
struct PlannedReturn<'a> {
    original: &'a DeliveryLine,
    order_line: &'a SalesLine,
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
    let order_id = original
        .sales_order_id
        .ok_or_else(|| SalesError::forbidden("delivery_not_from_an_order"))?;

    // Tier 1: the order and its lines.
    let order = orders::locked_order(tx, &entity_id, &order_id).await?;
    if order.book_id != spec.book_id {
        return Err(SalesError::forbidden("book_mismatch"));
    }
    orders::check_lifecycle(&order, CounterKind::Return)?;
    if spec.lines.is_empty() {
        return Err(SalesError::forbidden("lines_required"));
    }
    let delivery_ref = reference(
        tx,
        &entity_id,
        &order,
        DeliveryKind::Return,
        &spec.delivery_ref,
    )
    .await?;
    let order_lines = rows::list_lines_for_update(tx, &order.sales_order_id).await?;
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
        let order_line = original_line
            .sales_line_id
            .and_then(|id| order_lines.iter().find(|l| l.sales_line_id == id))
            .ok_or_else(|| SalesError::dependency("delivery_line_without_order_line"))?;
        if !seen.insert(original_line.delivery_line_id) {
            return Err(SalesError::forbidden(format!(
                "delivery_line_duplicated:{}",
                original_line.seq
            )));
        }
        orders::check_delta(order_line, CounterKind::Return, s.qty)?;
        let (returned_qty, returned_value) = totals
            .get(&original_line.delivery_line_id)
            .copied()
            .unwrap_or((Decimal::ZERO, Decimal::ZERO));
        let remaining = original_line.qty - returned_qty;
        if s.qty > remaining {
            return Err(SalesError::insufficient_residual(format!(
                "return_exceeds_delivered:{}:{remaining}:{}",
                order_line.seq, s.qty
            )));
        }
        planned.push(PlannedReturn {
            original: original_line,
            order_line,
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
        let per_uom = p.order_line.base_qty_per_uom.unwrap_or(Decimal::ONE);
        let base_qty = orders::base_quantity(p.qty, per_uom).ok_or_else(|| {
            SalesError::forbidden(format!("qty_not_exact_in_base_uom:{}", p.order_line.seq))
        })?;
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
                party_id: Some(order.party_id),
                header_id: None,
                lines: stock_lines
                    .iter()
                    .map(|s| inv_types::SourceDocumentLineSpec {
                        item_id: s.item_id,
                        qty: planned[s.at].qty,
                        uom: planned[s.at].order_line.uom_code.clone(),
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
                uom: p.order_line.uom_code.clone(),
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
                "unit_changed_since_order:{}",
                p.order_line.seq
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
        source_kind: "SALES_ORDER".to_string(),
        sales_order_id: Some(order.sales_order_id),
        header_id: None,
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
            sales_line_id: Some(p.order_line.sales_line_id),
            document_line_id: None,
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

    let deltas: Vec<CounterDelta> = planned
        .iter()
        .map(|p| CounterDelta {
            sales_line_id: p.order_line.sales_line_id,
            qty: p.qty,
        })
        .collect();
    let (order, order_lines) = orders::apply_counters(
        tx,
        &entity_id,
        &order,
        CounterKind::Return,
        &deltas,
        &inv.command_id,
    )
    .await?;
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
}
