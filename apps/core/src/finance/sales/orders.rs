//! The sales order lifecycle: a commitment to a customer that posts nothing.
//!
//! `create` writes a DRAFT, `update` replaces a draft's terms and lines at the
//! version the caller read, `confirm` numbers the order, freezes each stock
//! line's item and unit factor, warns when the customer's credit is stretched
//! and, when asked, earmarks stock at the order's warehouse. `cancel` ends a
//! draft or a confirmed order the customer holds nothing of; `close` ends a
//! part-delivered or delivered order short. Both release what is still
//! reserved. Deliveries (`apply_counters`) move the delivered and returned
//! counters, and the live lifecycle is always derived from them.
//!
//! Every id a command accepts is resolved within the caller's entity; one of
//! another entity is the same `not_found` as an unknown one.
//!
//! Lock order: the order header, then its lines by `seq`, then every stock
//! balance the command touches sorted by (item, warehouse, location), then the
//! reservations. A command that locks several balances takes them all before
//! the first reservation changes.

use std::collections::HashMap;

use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{self, CurrencyCode, Quantity, UnitPrice};
use crate::finance::inventory::reservations;
use crate::finance::inventory::rows as inv_rows;
use crate::finance::inventory::stock;
use crate::finance::inventory::types::{
    ReleaseReservationSpec, ReservationState, ReserveSpec, ResourceLifecycle,
};

use super::digest;
use super::error::SalesError;
use super::rows::{self, StateStamps};
use super::types::*;

const MAX_DESCRIPTION: usize = 512;
pub(super) const MAX_REF: usize = 127;
const MAX_MEMO: usize = 1024;
const MAX_REASON: usize = 512;
const MAX_UOM: usize = 32;
const MAX_TAX_CODE: usize = 31;
/// The most lines one order carries.
pub const MAX_LINES: usize = 500;
const PERCENT_SCALE: u32 = 6;
const MONEY_SCALE: u32 = 4;

// ---------------------------------------------------------------------------
// Pure rules
// ---------------------------------------------------------------------------

/// A line's money: the extension, the line discount and what is left, each
/// rounded to money the way the invoice calculator rounds them (half to even),
/// so the order and the invoice drafted from it agree to the cent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineAmounts {
    pub extension: Decimal,
    pub discount: Decimal,
    pub net: Decimal,
}

/// `extension = round4(qty x price)`, `discount = round4(extension x pct / 100)`,
/// `net = extension - discount`.
pub fn line_amounts(
    qty: Decimal,
    unit_price: Decimal,
    discount_percent: Decimal,
    currency: CurrencyCode,
) -> Result<LineAmounts, SalesError> {
    let qty = Quantity::new(qty)?;
    let price = UnitPrice::new(unit_price, currency)?;
    if discount_percent < Decimal::ZERO
        || discount_percent > Decimal::from(100u32)
        || discount_percent.normalize().scale() > PERCENT_SCALE
    {
        return Err(SalesError::forbidden("discount_percent_invalid"));
    }
    let extension = price.extended(&qty)?.amount.amount();
    let exact = extension
        .checked_mul(discount_percent)
        .and_then(|v| v.checked_div(Decimal::from(100u32)))
        .ok_or_else(|| SalesError::forbidden("discount_overflow"))?;
    let discount = exact.round_dp_with_strategy(MONEY_SCALE, RoundingStrategy::MidpointNearestEven);
    Ok(LineAmounts {
        extension,
        discount,
        net: extension - discount,
    })
}

/// The lifecycle a live order has, derived from its lines. A draft, a closed
/// and a cancelled order keep their state. Otherwise: nothing held by the
/// customer is CONFIRMED; something held with quantity still outstanding is
/// PARTIALLY_DELIVERED; something held and nothing outstanding is DELIVERED.
pub fn derive_lifecycle(current: OrderLifecycle, lines: &[SalesLine]) -> OrderLifecycle {
    if !current.is_live() {
        return current;
    }
    let held = lines.iter().any(|l| l.net_delivered() > Decimal::ZERO);
    let outstanding = lines.iter().any(|l| l.outstanding() > Decimal::ZERO);
    match (held, outstanding) {
        (false, _) => OrderLifecycle::Confirmed,
        (true, true) => OrderLifecycle::PartiallyDelivered,
        (true, false) => OrderLifecycle::Delivered,
    }
}

/// Base quantity of `qty` line units: exact, never rounded.
pub fn base_quantity(qty: Decimal, per_uom: Decimal) -> Option<Decimal> {
    let exact = qty.checked_mul(per_uom)?.normalize();
    (exact.scale() <= 8).then_some(exact)
}

pub(super) fn trimmed(
    raw: &Option<String>,
    max: usize,
    what: &str,
) -> Result<Option<String>, SalesError> {
    match raw.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) if s.chars().count() > max => Err(SalesError::forbidden(format!("{what}_invalid"))),
        Some(s) => Ok(Some(s.to_string())),
    }
}

// ---------------------------------------------------------------------------
// Resolution within the caller's entity
// ---------------------------------------------------------------------------

async fn resolve_customer(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<rows::CustomerRef, SalesError> {
    let customer = rows::get_customer(tx, entity_id, party_id)
        .await?
        .ok_or_else(|| SalesError::not_found("parties", party_id))?;
    if !customer.active {
        return Err(SalesError::forbidden("party_inactive"));
    }
    if !customer.is_customer {
        return Err(SalesError::forbidden("party_not_customer"));
    }
    Ok(customer)
}

pub(super) async fn resolve_book(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
) -> Result<(), SalesError> {
    match context::books::get_book(tx, *book_id).await? {
        Some(book) if book.entity_id == *entity_id => Ok(()),
        _ => Err(SalesError::not_found("books", book_id)),
    }
}

async fn resolve_warehouse(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    warehouse_id: &Uuid,
) -> Result<(), SalesError> {
    let warehouse = inv_rows::get_warehouse(tx, entity_id, warehouse_id)
        .await?
        .ok_or_else(|| SalesError::not_found("inv_warehouses", warehouse_id))?;
    if warehouse.lifecycle != ResourceLifecycle::Active {
        return Err(SalesError::forbidden(format!(
            "warehouse_inactive:{warehouse_id}"
        )));
    }
    Ok(())
}

/// The caller's header terms, validated.
struct Terms {
    order_ref: Option<String>,
    order_ref_norm: Option<String>,
    memo: Option<String>,
}

fn validate_terms(
    order_ref: &Option<String>,
    memo: &Option<String>,
    warehouse_id: Option<Uuid>,
    reserve_stock: bool,
) -> Result<Terms, SalesError> {
    let order_ref = trimmed(order_ref, MAX_REF, "order_ref")?;
    let order_ref_norm = order_ref.as_ref().map(|r| r.to_uppercase());
    let memo = trimmed(memo, MAX_MEMO, "memo")?;
    if reserve_stock && warehouse_id.is_none() {
        return Err(SalesError::forbidden("warehouse_required_to_reserve"));
    }
    Ok(Terms {
        order_ref,
        order_ref_norm,
        memo,
    })
}

/// Validate every line and build the rows, with the order total. The catalog
/// items are looked up once within the entity; a line's stock link is resolved
/// at confirm, not here.
async fn prepare_lines(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    order_id: &Uuid,
    currency: CurrencyCode,
    specs: &[SalesLineSpec],
) -> Result<(Vec<SalesLine>, Decimal), SalesError> {
    if specs.is_empty() {
        return Err(SalesError::forbidden("lines_required"));
    }
    if specs.len() > MAX_LINES {
        return Err(SalesError::forbidden("too_many_lines"));
    }
    let catalog_ids: Vec<Uuid> = specs.iter().filter_map(|l| l.catalog_item_id).collect();
    let catalog = rows::catalog_refs(tx, entity_id, &catalog_ids).await?;
    let mut total = Decimal::ZERO;
    let mut lines = Vec::with_capacity(specs.len());
    for (i, spec) in specs.iter().enumerate() {
        let seq = i32::try_from(i + 1).map_err(|_| SalesError::forbidden("too_many_lines"))?;
        let description = spec.description.trim();
        if description.is_empty() || description.chars().count() > MAX_DESCRIPTION {
            return Err(SalesError::forbidden(format!("description_invalid:{seq}")));
        }
        if spec.ordered_qty <= Decimal::ZERO {
            return Err(SalesError::forbidden(format!("qty_not_positive:{seq}")));
        }
        let uom_code = trimmed(&spec.uom_code, MAX_UOM, "uom_code")?.map(|u| u.to_uppercase());
        let tax_code = trimmed(&spec.tax_code, MAX_TAX_CODE, "tax_code")?;
        if let Some(id) = spec.catalog_item_id {
            let item = catalog
                .get(&id)
                .ok_or_else(|| SalesError::not_found("catalog_items", id))?;
            if !item.active {
                return Err(SalesError::forbidden(format!(
                    "catalog_item_inactive:{seq}"
                )));
            }
        }
        if let Some(code) = &tax_code {
            if !rows::tax_code_active(tx, code).await? {
                return Err(SalesError::forbidden(format!("tax_code_unknown:{seq}")));
            }
        }
        let amounts = line_amounts(
            spec.ordered_qty,
            spec.unit_price,
            spec.discount_percent,
            currency,
        )?;
        total = total
            .checked_add(amounts.net)
            .ok_or_else(|| SalesError::forbidden("total_overflow"))?;
        lines.push(SalesLine {
            sales_line_id: digest::line_identity(order_id, seq),
            entity_id: *entity_id,
            sales_order_id: *order_id,
            seq,
            catalog_item_id: spec.catalog_item_id,
            inv_item_id: None,
            description: description.to_string(),
            uom_code,
            ordered_qty: spec.ordered_qty,
            base_qty_per_uom: None,
            unit_price: spec.unit_price,
            discount_percent: spec.discount_percent,
            tax_code,
            extended_amount: amounts.net,
            delivered_qty: Decimal::ZERO,
            returned_qty: Decimal::ZERO,
            cancelled_qty: Decimal::ZERO,
            reservation_id: None,
            row_version: 1,
        });
    }
    Ok((lines, total))
}

fn check_expected(order: &SalesOrder, expected: Option<i64>) -> Result<(), SalesError> {
    match expected {
        Some(v) if v != order.row_version => Err(SalesError::version_conflict(
            "sales_orders",
            order.sales_order_id,
        )),
        _ => Ok(()),
    }
}

pub(super) async fn locked_order(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    order_id: &Uuid,
) -> Result<SalesOrder, SalesError> {
    rows::get_order_for_update(tx, entity_id, order_id)
        .await?
        .ok_or_else(|| SalesError::not_found("sales_orders", order_id))
}

// ---------------------------------------------------------------------------
// create and update
// ---------------------------------------------------------------------------

pub struct OrderOutcome {
    pub order: SalesOrder,
    pub lines: Vec<SalesLine>,
    pub deduplicated: bool,
}

/// `sales.order.create` — a DRAFT order. The customer must carry the CUSTOMER
/// role; the currency is the entity's functional one.
pub async fn create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SalesOrderCreateSpec,
) -> Result<OrderOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    let book_id = spec
        .book_id
        .or_else(|| ctx.book_id())
        .ok_or_else(|| SalesError::forbidden("book_required"))?;
    resolve_book(tx, &entity_id, &book_id).await?;
    let profile = context::get_entity_profile(tx, entity_id)
        .await?
        .ok_or_else(|| SalesError::dependency("entity_profile_missing"))?;
    let functional = profile.functional_currency;
    let currency = match &spec.currency {
        None => functional,
        Some(raw) => {
            let currency = CurrencyCode::parse(raw)?;
            if currency != functional {
                return Err(SalesError::forbidden(format!(
                    "order_currency_not_functional:{}:{}",
                    currency.as_str(),
                    functional.as_str()
                )));
            }
            currency
        }
    };
    let terms = validate_terms(
        &spec.order_ref,
        &spec.memo,
        spec.warehouse_id,
        spec.reserve_stock,
    )?;

    let order_id = digest::order_identity(&inv.command_id);
    if let Some(order) = rows::get_order(tx, &entity_id, &order_id).await? {
        let lines = rows::list_lines(tx, &order_id).await?;
        return Ok(OrderOutcome {
            order,
            lines,
            deduplicated: true,
        });
    }
    resolve_customer(tx, &entity_id, &spec.party_id).await?;
    if let Some(warehouse_id) = &spec.warehouse_id {
        resolve_warehouse(tx, &entity_id, warehouse_id).await?;
    }
    let (lines, total) = prepare_lines(tx, &entity_id, &order_id, currency, &spec.lines).await?;
    if let Some(norm) = &terms.order_ref_norm {
        if rows::order_ref_in_use(tx, &entity_id, &spec.party_id, norm, None).await? {
            return Err(SalesError::idempotency_conflict("sales_orders", norm));
        }
    }

    let principal = ctx.principal();
    let order = rows::insert_order(
        tx,
        &SalesOrder {
            sales_order_id: order_id,
            entity_id,
            book_id,
            party_id: spec.party_id,
            order_number: None,
            order_ref: terms.order_ref,
            order_ref_norm: terms.order_ref_norm,
            order_date: spec.order_date,
            requested_date: spec.requested_date,
            currency: currency.as_str().to_string(),
            warehouse_id: spec.warehouse_id,
            lifecycle: OrderLifecycle::Draft,
            reserve_stock: spec.reserve_stock,
            ordered_total: total,
            memo: terms.memo,
            confirmed_command_id: None,
            confirmed_at: None,
            closed_command_id: None,
            closed_at: None,
            event_seq: 1,
            created_command_id: inv.command_id,
            created_by_kind: principal.kind_str().to_string(),
            created_by_id: principal.id(),
            row_version: 1,
        },
    )
    .await?;
    for line in &lines {
        rows::insert_line(tx, line).await?;
    }
    rows::insert_event(
        tx,
        &entity_id,
        &order_id,
        1,
        OrderEventKind::Created,
        &serde_json::json!({
            "party_id": spec.party_id.to_string(),
            "ordered_total": crate::render::format_money(&total),
            "currency": currency.as_str(),
            "lines": lines.len(),
        }),
        &inv.command_id,
        &digest::event_identity(&inv.command_id, "created"),
    )
    .await?;
    let lines = rows::list_lines(tx, &order_id).await?;
    Ok(OrderOutcome {
        order,
        lines,
        deduplicated: false,
    })
}

/// `sales.order.update` — replace a draft's terms and lines. The caller names
/// the version it read; a draft that moved since is `VERSION_CONFLICT`.
pub async fn update(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SalesOrderUpdateSpec,
) -> Result<OrderOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    let order = locked_order(tx, &entity_id, &spec.sales_order_id).await?;
    if order.lifecycle != OrderLifecycle::Draft {
        return Err(SalesError::forbidden(format!(
            "update_requires_draft:{}",
            order.lifecycle.as_str()
        )));
    }
    check_expected(&order, Some(spec.expected_version))?;
    let currency = CurrencyCode::parse(&order.currency)?;
    let terms = validate_terms(
        &spec.order_ref,
        &spec.memo,
        spec.warehouse_id,
        spec.reserve_stock,
    )?;
    resolve_customer(tx, &entity_id, &spec.party_id).await?;
    if let Some(warehouse_id) = &spec.warehouse_id {
        resolve_warehouse(tx, &entity_id, warehouse_id).await?;
    }
    let (lines, total) =
        prepare_lines(tx, &entity_id, &order.sales_order_id, currency, &spec.lines).await?;
    if let Some(norm) = &terms.order_ref_norm {
        if rows::order_ref_in_use(
            tx,
            &entity_id,
            &spec.party_id,
            norm,
            Some(&order.sales_order_id),
        )
        .await?
        {
            return Err(SalesError::idempotency_conflict("sales_orders", norm));
        }
    }

    rows::delete_lines(tx, &order.sales_order_id).await?;
    for line in &lines {
        rows::insert_line(tx, line).await?;
    }
    let event_seq = order.event_seq + 1;
    let next = rows::update_order_terms(
        tx,
        &SalesOrder {
            party_id: spec.party_id,
            order_ref: terms.order_ref,
            order_ref_norm: terms.order_ref_norm,
            order_date: spec.order_date,
            requested_date: spec.requested_date,
            warehouse_id: spec.warehouse_id,
            reserve_stock: spec.reserve_stock,
            memo: terms.memo,
            ..order
        },
        total,
        event_seq,
    )
    .await?;
    rows::insert_event(
        tx,
        &entity_id,
        &next.sales_order_id,
        event_seq,
        OrderEventKind::Updated,
        &serde_json::json!({
            "party_id": next.party_id.to_string(),
            "ordered_total": crate::render::format_money(&total),
            "lines": lines.len(),
        }),
        &inv.command_id,
        &digest::event_identity(&inv.command_id, "updated"),
    )
    .await?;
    let lines = rows::list_lines(tx, &next.sales_order_id).await?;
    Ok(OrderOutcome {
        order: next,
        lines,
        deduplicated: false,
    })
}

// ---------------------------------------------------------------------------
// confirm
// ---------------------------------------------------------------------------

pub struct ConfirmOutcome {
    pub order: SalesOrder,
    pub lines: Vec<SalesLine>,
    /// Set when the customer's exposure passes their credit limit.
    pub credit_warning: Option<CreditWarning>,
    /// The reservations made, one per stock line, in line order.
    pub reservations: Vec<Uuid>,
}

/// A stock line resolved at confirm.
struct StockPlan {
    seq: i32,
    line_id: Uuid,
    item_id: Uuid,
    per_uom: Decimal,
    base_qty: Decimal,
}

/// `sales.order.confirm` — DRAFT to CONFIRMED.
pub async fn confirm(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SalesOrderConfirmSpec,
) -> Result<ConfirmOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    let order = locked_order(tx, &entity_id, &spec.sales_order_id).await?;
    if order.lifecycle != OrderLifecycle::Draft {
        return Err(SalesError::forbidden(format!(
            "confirm_requires_draft:{}",
            order.lifecycle.as_str()
        )));
    }
    check_expected(&order, spec.expected_version)?;
    let customer = resolve_customer(tx, &entity_id, &order.party_id).await?;
    let lines = rows::list_lines_for_update(tx, &order.sales_order_id).await?;
    if lines.is_empty() {
        return Err(SalesError::forbidden("lines_required"));
    }

    // Resolve each line's stock link once, within the entity.
    let catalog_ids: Vec<Uuid> = lines.iter().filter_map(|l| l.catalog_item_id).collect();
    let catalog = rows::catalog_refs(tx, &entity_id, &catalog_ids).await?;
    let mut plans: Vec<StockPlan> = Vec::new();
    for line in &lines {
        let Some(catalog_id) = line.catalog_item_id else {
            continue;
        };
        let item = catalog
            .get(&catalog_id)
            .ok_or_else(|| SalesError::not_found("catalog_items", catalog_id))?;
        if !item.active {
            return Err(SalesError::forbidden(format!(
                "catalog_item_inactive:{}",
                line.seq
            )));
        }
        let Some(inv_item_id) = item.inv_item_id else {
            continue;
        };
        let stock_item = stock::resolve_item(tx, &entity_id, &inv_item_id).await?;
        let per_uom = match &line.uom_code {
            None => Decimal::ONE,
            Some(uom) => inv_rows::uom_per_base(tx, &stock_item, &stock::normalize_uom(uom))
                .await?
                .ok_or_else(|| {
                    SalesError::forbidden(format!("uom_not_convertible:{}", line.seq))
                })?,
        };
        let base_qty = base_quantity(line.ordered_qty, per_uom).ok_or_else(|| {
            SalesError::forbidden(format!("qty_not_exact_in_base_uom:{}", line.seq))
        })?;
        plans.push(StockPlan {
            seq: line.seq,
            line_id: line.sales_line_id,
            item_id: inv_item_id,
            per_uom,
            base_qty,
        });
    }

    // Earmark stock when asked: every balance first, in sorted order, then one
    // reservation per stock line.
    let mut reservations: HashMap<Uuid, Uuid> = HashMap::new();
    if order.reserve_stock {
        let warehouse_id = order
            .warehouse_id
            .ok_or_else(|| SalesError::forbidden("warehouse_required_to_reserve"))?;
        let (_, location) = stock::resolve_stock_site(tx, &entity_id, &warehouse_id, None).await?;
        let keys: Vec<(Uuid, Uuid, Uuid)> = plans
            .iter()
            .map(|p| (p.item_id, warehouse_id, location.location_id))
            .collect();
        stock::lock_balances_sorted(tx, &entity_id, &keys).await?;
        for plan in &plans {
            let slot = u32::try_from(plan.seq - 1)
                .map_err(|_| SalesError::dependency("line_seq_invalid"))?;
            let made = reservations::reserve_at(
                tx,
                ctx,
                inv,
                &ReserveSpec {
                    item_id: plan.item_id,
                    warehouse_id,
                    location_id: None,
                    qty: plan.base_qty,
                    uom: None,
                    source_document_id: None,
                    expires_on: None,
                },
                slot,
            )
            .await?;
            reservations.insert(plan.line_id, made.reservation.reservation_id);
        }
    }
    for plan in &plans {
        rows::freeze_line_stock(
            tx,
            &plan.line_id,
            &plan.item_id,
            plan.per_uom,
            reservations.get(&plan.line_id).copied(),
        )
        .await?;
    }

    // The credit position, with this order counted in.
    let credit_warning = match customer.credit_limit {
        None => None,
        Some(limit) => {
            let open_receivables =
                rows::open_receivables(tx, &entity_id, &order.party_id, &order.currency).await?;
            let others = rows::outstanding_order_value(
                tx,
                &entity_id,
                &order.party_id,
                &order.sales_order_id,
            )
            .await?;
            let warning = CreditWarning {
                credit_limit: limit,
                open_receivables,
                open_orders: others + order.ordered_total,
            };
            (warning.exposure() > limit).then_some(warning)
        }
    };

    let number = digest::order_number(rows::next_order_number(tx, &entity_id).await?);
    let event_seq = order.event_seq + 1;
    let confirmed = rows::update_order_state(
        tx,
        &order.sales_order_id,
        OrderLifecycle::Confirmed,
        event_seq,
        StateStamps {
            order_number: Some(&number),
            confirmed_by: Some(inv.command_id),
            ..StateStamps::default()
        },
    )
    .await?;
    let reserved: Vec<Uuid> = lines
        .iter()
        .filter_map(|l| reservations.get(&l.sales_line_id).copied())
        .collect();
    rows::insert_event(
        tx,
        &entity_id,
        &confirmed.sales_order_id,
        event_seq,
        OrderEventKind::Confirmed,
        &serde_json::json!({
            "order_number": number,
            "reserved": reserved.iter().map(Uuid::to_string).collect::<Vec<_>>(),
            "credit_warning": credit_warning.is_some(),
        }),
        &inv.command_id,
        &digest::event_identity(&inv.command_id, "confirmed"),
    )
    .await?;
    let lines = rows::list_lines(tx, &confirmed.sales_order_id).await?;
    Ok(ConfirmOutcome {
        order: confirmed,
        lines,
        credit_warning,
        reservations: reserved,
    })
}

// ---------------------------------------------------------------------------
// cancel and close
// ---------------------------------------------------------------------------

/// A reservation freed by a cancel or a close.
pub struct Released {
    pub sales_line_id: Uuid,
    pub reservation_id: Uuid,
    pub qty: Decimal,
}

/// Release what the order still holds in reservations: every balance in sorted
/// order first, then each active reservation in full, in line order.
async fn release_reservations(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    lines: &[SalesLine],
) -> Result<Vec<Released>, SalesError> {
    let entity_id = ctx.entity_id();
    let mut active = Vec::new();
    for line in lines {
        let Some(reservation_id) = line.reservation_id else {
            continue;
        };
        let reservation = inv_rows::get_reservation(tx, &entity_id, &reservation_id)
            .await?
            .ok_or_else(|| SalesError::not_found("inv_reservations", reservation_id))?;
        if reservation.state == ReservationState::Active
            && reservation.qty_outstanding > Decimal::ZERO
        {
            active.push((line.sales_line_id, reservation));
        }
    }
    let keys: Vec<(Uuid, Uuid, Uuid)> = active
        .iter()
        .map(|(_, r)| (r.item_id, r.warehouse_id, r.location_id))
        .collect();
    stock::lock_balances_sorted(tx, &entity_id, &keys).await?;
    let mut released = Vec::with_capacity(active.len());
    for (slot, (sales_line_id, reservation)) in active.into_iter().enumerate() {
        let slot = u32::try_from(slot).map_err(|_| SalesError::dependency("reservation_slot"))?;
        let out = reservations::release_at(
            tx,
            ctx,
            inv,
            &ReleaseReservationSpec {
                reservation_id: reservation.reservation_id,
                qty: None,
            },
            slot,
        )
        .await?;
        let freed = reservation.qty_outstanding - out.reservation.qty_outstanding;
        released.push(Released {
            sales_line_id,
            reservation_id: reservation.reservation_id,
            qty: freed,
        });
    }
    Ok(released)
}

pub struct EndOutcome {
    pub order: SalesOrder,
    pub lines: Vec<SalesLine>,
    pub released: Vec<Released>,
    /// Per line, the outstanding quantity the command cancelled.
    pub cancelled: Vec<(Uuid, Decimal)>,
}

/// Cancel every line's outstanding quantity, release the reservations, move the
/// order to its terminal state and journal both.
async fn end_order(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    order: &SalesOrder,
    lines: &[SalesLine],
    terminal: OrderLifecycle,
    reason: Option<String>,
) -> Result<EndOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    let released = release_reservations(tx, ctx, inv, lines).await?;
    let mut event_seq = order.event_seq;
    for (i, r) in released.iter().enumerate() {
        event_seq += 1;
        rows::insert_event(
            tx,
            &entity_id,
            &order.sales_order_id,
            event_seq,
            OrderEventKind::ReservationReleased,
            &serde_json::json!({
                "sales_line_id": r.sales_line_id.to_string(),
                "reservation_id": r.reservation_id.to_string(),
                "qty": r.qty.to_string(),
            }),
            &inv.command_id,
            &digest::event_identity(&inv.command_id, &format!("reservation-released:{i}")),
        )
        .await?;
    }
    let mut cancelled = Vec::new();
    for line in lines {
        let outstanding = line.outstanding();
        if outstanding > Decimal::ZERO {
            rows::add_line_counters(
                tx,
                &line.sales_line_id,
                Decimal::ZERO,
                Decimal::ZERO,
                outstanding,
            )
            .await?;
            cancelled.push((line.sales_line_id, outstanding));
        }
    }
    event_seq += 1;
    let next = rows::update_order_state(
        tx,
        &order.sales_order_id,
        terminal,
        event_seq,
        StateStamps {
            closed_by: Some(inv.command_id),
            ..StateStamps::default()
        },
    )
    .await?;
    let (kind, key) = match terminal {
        OrderLifecycle::Cancelled => (OrderEventKind::Cancelled, "cancelled"),
        _ => (OrderEventKind::Closed, "closed"),
    };
    rows::insert_event(
        tx,
        &entity_id,
        &next.sales_order_id,
        event_seq,
        kind,
        &serde_json::json!({
            "reason": reason,
            "cancelled": cancelled.iter().map(|(line, qty)| serde_json::json!({
                "sales_line_id": line.to_string(),
                "qty": qty.to_string(),
            })).collect::<Vec<_>>(),
        }),
        &inv.command_id,
        &digest::event_identity(&inv.command_id, key),
    )
    .await?;
    let lines = rows::list_lines(tx, &next.sales_order_id).await?;
    Ok(EndOutcome {
        order: next,
        lines,
        released,
        cancelled,
    })
}

/// `sales.order.cancel` — a draft, or a confirmed order the customer holds
/// nothing of. The whole order is cancelled and its reservations released.
pub async fn cancel(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SalesOrderCancelSpec,
) -> Result<EndOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    let reason = trimmed(&spec.reason, MAX_REASON, "reason")?;
    let order = locked_order(tx, &entity_id, &spec.sales_order_id).await?;
    if !matches!(
        order.lifecycle,
        OrderLifecycle::Draft | OrderLifecycle::Confirmed
    ) {
        return Err(SalesError::forbidden(format!(
            "cancel_not_allowed:{}",
            order.lifecycle.as_str()
        )));
    }
    check_expected(&order, spec.expected_version)?;
    let lines = rows::list_lines_for_update(tx, &order.sales_order_id).await?;
    if lines.iter().any(|l| l.net_delivered() > Decimal::ZERO) {
        return Err(SalesError::forbidden("cancel_after_delivery"));
    }
    end_order(
        tx,
        ctx,
        inv,
        &order,
        &lines,
        OrderLifecycle::Cancelled,
        reason,
    )
    .await
}

/// `sales.order.close` — a part-delivered or delivered order is closed short:
/// the quantity still outstanding is cancelled and the reservations released.
pub async fn close(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SalesOrderCloseSpec,
) -> Result<EndOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    let reason = trimmed(&spec.reason, MAX_REASON, "reason")?;
    let order = locked_order(tx, &entity_id, &spec.sales_order_id).await?;
    if !matches!(
        order.lifecycle,
        OrderLifecycle::PartiallyDelivered | OrderLifecycle::Delivered
    ) {
        return Err(SalesError::forbidden(format!(
            "close_requires_delivery:{}",
            order.lifecycle.as_str()
        )));
    }
    check_expected(&order, spec.expected_version)?;
    let lines = rows::list_lines_for_update(tx, &order.sales_order_id).await?;
    end_order(tx, ctx, inv, &order, &lines, OrderLifecycle::Closed, reason).await
}

// ---------------------------------------------------------------------------
// the delivered and returned counters
// ---------------------------------------------------------------------------

/// Which counter a delivery step moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CounterKind {
    Delivery,
    Return,
}

/// A quantity, in the line's unit, moved against one order line.
#[derive(Debug, Clone)]
pub struct CounterDelta {
    pub sales_line_id: Uuid,
    pub qty: Decimal,
}

/// Refuse a step the order's lifecycle does not allow: a delivery needs a
/// confirmed or part-delivered order, a return any live order or a closed one.
pub fn check_lifecycle(order: &SalesOrder, kind: CounterKind) -> Result<(), SalesError> {
    let allowed = match kind {
        CounterKind::Delivery => matches!(
            order.lifecycle,
            OrderLifecycle::Confirmed | OrderLifecycle::PartiallyDelivered
        ),
        CounterKind::Return => {
            order.lifecycle.is_live() || order.lifecycle == OrderLifecycle::Closed
        }
    };
    if allowed {
        return Ok(());
    }
    Err(SalesError::forbidden(format!(
        "order_not_{}:{}",
        match kind {
            CounterKind::Delivery => "deliverable",
            CounterKind::Return => "returnable",
        },
        order.lifecycle.as_str()
    )))
}

/// Check one quantity against an order line and return the deltas it makes to
/// the delivered and returned counters. A delivery never exceeds the line's
/// outstanding quantity and a return never exceeds what the customer holds.
pub fn check_delta(
    line: &SalesLine,
    kind: CounterKind,
    qty: Decimal,
) -> Result<(Decimal, Decimal), SalesError> {
    Quantity::new(qty)?;
    if qty <= Decimal::ZERO {
        return Err(SalesError::forbidden(format!(
            "qty_not_positive:{}",
            line.seq
        )));
    }
    match kind {
        CounterKind::Delivery => {
            let outstanding = line.outstanding();
            if qty > outstanding {
                return Err(SalesError::insufficient_residual(format!(
                    "delivery_exceeds_outstanding:{}:{outstanding}:{qty}",
                    line.seq
                )));
            }
            Ok((qty, Decimal::ZERO))
        }
        CounterKind::Return => {
            let held = line.net_delivered();
            if qty > held {
                return Err(SalesError::insufficient_residual(format!(
                    "return_exceeds_delivered:{}:{held}:{qty}",
                    line.seq
                )));
            }
            Ok((Decimal::ZERO, qty))
        }
    }
}

/// Move the delivered (or returned) counters of a locked order and re-derive
/// its lifecycle: the one writer of those counters, called by the delivery
/// commands inside their transaction. A delivery never exceeds a line's
/// outstanding quantity and a return never exceeds what the customer holds, so
/// `returned <= delivered` and `delivered - returned + cancelled <= ordered`
/// keep holding. The order must have been read with `get_order_for_update`.
pub async fn apply_counters(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    order: &SalesOrder,
    kind: CounterKind,
    deltas: &[CounterDelta],
    command_id: &Uuid,
) -> Result<(SalesOrder, Vec<SalesLine>), SalesError> {
    check_lifecycle(order, kind)?;
    if deltas.is_empty() {
        return Err(SalesError::forbidden("lines_required"));
    }
    let mut current: HashMap<Uuid, SalesLine> =
        rows::list_lines_for_update(tx, &order.sales_order_id)
            .await?
            .into_iter()
            .map(|l| (l.sales_line_id, l))
            .collect();
    for delta in deltas {
        let line = current
            .get(&delta.sales_line_id)
            .ok_or_else(|| SalesError::not_found("sales_order_lines", delta.sales_line_id))?;
        let (d_delivered, d_returned) = check_delta(line, kind, delta.qty)?;
        let updated = rows::add_line_counters(
            tx,
            &delta.sales_line_id,
            d_delivered,
            d_returned,
            Decimal::ZERO,
        )
        .await?;
        current.insert(updated.sales_line_id, updated);
    }
    let mut lines: Vec<SalesLine> = current.into_values().collect();
    lines.sort_by_key(|l| l.seq);
    let lifecycle = derive_lifecycle(order.lifecycle, &lines);
    let event_seq = order.event_seq + 1;
    let next = rows::update_order_state(
        tx,
        &order.sales_order_id,
        lifecycle,
        event_seq,
        StateStamps::default(),
    )
    .await?;
    let (event_kind, key) = match kind {
        CounterKind::Delivery => (OrderEventKind::Delivered, "delivered"),
        CounterKind::Return => (OrderEventKind::Returned, "returned"),
    };
    rows::insert_event(
        tx,
        entity_id,
        &next.sales_order_id,
        event_seq,
        event_kind,
        &serde_json::json!({
            "lifecycle": lifecycle.as_str(),
            "lines": deltas.iter().map(|d| serde_json::json!({
                "sales_line_id": d.sales_line_id.to_string(),
                "qty": d.qty.to_string(),
            })).collect::<Vec<_>>(),
        }),
        command_id,
        &digest::event_identity(command_id, key),
    )
    .await?;
    Ok((next, lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eur() -> CurrencyCode {
        CurrencyCode::parse("EUR").unwrap()
    }

    fn d(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    fn line(ordered: &str, delivered: &str, returned: &str, cancelled: &str) -> SalesLine {
        SalesLine {
            sales_line_id: Uuid::from_u128(1),
            entity_id: Uuid::from_u128(2),
            sales_order_id: Uuid::from_u128(3),
            seq: 1,
            catalog_item_id: None,
            inv_item_id: None,
            description: "x".into(),
            uom_code: None,
            ordered_qty: d(ordered),
            base_qty_per_uom: None,
            unit_price: d("1"),
            discount_percent: Decimal::ZERO,
            tax_code: None,
            extended_amount: d(ordered),
            delivered_qty: d(delivered),
            returned_qty: d(returned),
            cancelled_qty: d(cancelled),
            reservation_id: None,
            row_version: 1,
        }
    }

    #[test]
    fn a_line_is_the_extension_less_its_discount() {
        let a = line_amounts(d("3"), d("19.99"), d("10"), eur()).unwrap();
        assert_eq!(a.extension, d("59.97"));
        assert_eq!(a.discount, d("5.997").round_dp(4));
        assert_eq!(a.net, d("53.973"));
        let none = line_amounts(d("2"), d("0.125"), Decimal::ZERO, eur()).unwrap();
        assert_eq!(none.extension, d("0.25"));
        assert_eq!(none.discount, Decimal::ZERO);
        assert_eq!(none.net, d("0.25"));
    }

    #[test]
    fn rounding_is_half_to_even_like_the_invoice_calculator() {
        // 0.00005 rounds to 0.0000 (even), 0.00015 to 0.0002.
        let a = line_amounts(d("1"), d("0.00005"), Decimal::ZERO, eur()).unwrap();
        assert_eq!(a.extension, Decimal::ZERO);
        let b = line_amounts(d("1"), d("0.00015"), Decimal::ZERO, eur()).unwrap();
        assert_eq!(b.extension, d("0.0002"));
    }

    #[test]
    fn a_discount_outside_zero_to_one_hundred_or_too_fine_is_refused() {
        for bad in ["-0.000001", "100.000001", "10.0000001"] {
            let e = line_amounts(d("1"), d("1"), d(bad), eur()).unwrap_err();
            assert_eq!(e.reason(), "discount_percent_invalid", "{bad}");
        }
        assert!(line_amounts(d("1"), d("1"), d("100"), eur()).is_ok());
        assert!(line_amounts(d("1"), d("1"), d("0.000001"), eur()).is_ok());
    }

    #[test]
    fn the_lifecycle_is_derived_from_the_counters() {
        use OrderLifecycle::*;
        let live = Confirmed;
        assert_eq!(
            derive_lifecycle(live, &[line("5", "0", "0", "0")]),
            Confirmed
        );
        assert_eq!(
            derive_lifecycle(live, &[line("5", "2", "0", "0")]),
            PartiallyDelivered
        );
        assert_eq!(
            derive_lifecycle(live, &[line("5", "5", "0", "0")]),
            Delivered
        );
        // A return puts quantity back on the order.
        assert_eq!(
            derive_lifecycle(Delivered, &[line("5", "5", "2", "0")]),
            PartiallyDelivered
        );
        assert_eq!(
            derive_lifecycle(PartiallyDelivered, &[line("5", "2", "2", "0")]),
            Confirmed
        );
        // Cancelled quantity is not outstanding.
        assert_eq!(
            derive_lifecycle(live, &[line("5", "3", "0", "2")]),
            Delivered
        );
        // Two lines: one done, one not.
        assert_eq!(
            derive_lifecycle(live, &[line("5", "5", "0", "0"), line("4", "0", "0", "0")]),
            PartiallyDelivered
        );
        // Draft and the terminal states keep their state.
        for state in [Draft, Closed, Cancelled] {
            assert_eq!(derive_lifecycle(state, &[line("5", "5", "0", "0")]), state);
        }
    }

    #[test]
    fn base_quantity_is_exact_or_absent() {
        assert_eq!(base_quantity(d("3"), d("12")), Some(d("36")));
        assert_eq!(base_quantity(d("0.5"), d("0.25")), Some(d("0.125")));
        // Nine places do not fit the eight-place grid.
        assert_eq!(base_quantity(d("0.000000001"), d("1")), None);
        assert_eq!(base_quantity(d("1.00000000"), d("1")), Some(d("1")));
    }

    #[test]
    fn outstanding_and_net_delivered_follow_the_counters() {
        let l = line("10", "6", "2", "1");
        assert_eq!(l.net_delivered(), d("4"));
        assert_eq!(l.outstanding(), d("5"));
    }
}
