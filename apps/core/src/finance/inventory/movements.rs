//! The posting movement commands — receipt, issue, and adjustment.
//!
//! Each runs inside the command's unit of work: resolve → lock the
//! balance `FOR UPDATE` → backdate guard → fold → journal through the
//! bridge → movement + layer + balance write. Any `Err` rolls back the
//! stock fold AND the journal together — the "failed issue changes
//! neither stock nor ledger" invariant is structural, not asserted.

use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

use super::digest;
use super::error::InventoryError;
use super::rows;
use super::stock::{self, MovementPlan};
use super::types::*;

/// What a posting movement produced — the folded movement, the
/// post-fold balance, the committed journal (if the value was
/// non-zero), and a consumed reservation when the issue carried one.
pub struct MovementOutcome {
    pub movement: StockMovement,
    pub balance: StockBalance,
    pub journal: Option<(Uuid, String)>,
    pub reservation: Option<Reservation>,
}

/// Validate the spec's `unit_cost`: non-negative and already on the
/// scale-8 grid (we never round a caller's declared cost).
fn unit_cost_of(raw: Decimal) -> Result<Decimal, InventoryError> {
    if raw.is_sign_negative() {
        return Err(InventoryError::forbidden("unit_cost_negative"));
    }
    if raw.normalize().scale() > 8 {
        return Err(InventoryError::forbidden("unit_cost_scale"));
    }
    Ok(raw)
}

/// `inventory.receipt` — fold stock in at `qty × unit_cost` and post the
/// receipt journal (DR inventory / CR `offset_account_number`).
pub async fn receipt(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReceiptSpec,
) -> Result<MovementOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    let item = stock::resolve_item(tx, &entity_id, &spec.item_id).await?;
    let (_warehouse, location) = stock::resolve_stock_site(
        tx,
        &entity_id,
        &spec.warehouse_id,
        spec.location_id.as_ref(),
    )
    .await?;
    let policy = stock::resolve_costing_policy(tx, &entity_id, &spec.book_id).await?;
    let qty = stock::base_qty(tx, &item, spec.qty, spec.uom.as_deref()).await?;
    let unit_cost = unit_cost_of(spec.unit_cost)?;
    let exact_value = spec.exact_value.map(exact_value_of).transpose()?;
    if let Some(mid) = spec.source_movement_id {
        check_source_movement(tx, &entity_id, &item, &mid).await?;
    }

    let balance = stock::lock_balance(
        tx,
        &entity_id,
        &item.item_id,
        &spec.warehouse_id,
        &location.location_id,
    )
    .await?;
    stock::check_backdate(tx, &balance, &spec.accounting_date).await?;

    // `unit_cost` is declared per DECLARED uom — the folded value is
    // `spec.qty × unit_cost` (or the caller's exact value); the movement
    // records the derived per-base cost.
    let value = match exact_value {
        Some(v) => v,
        None => stock::inbound_value(spec.qty, unit_cost)?,
    };
    let unit_cost = value
        .checked_div(qty)
        .ok_or_else(|| InventoryError::dependency("base_unit_cost_overflow"))?
        .round_dp_with_strategy(8, RoundingStrategy::MidpointNearestEven);

    // Journal first (account tier inside the bridge) — the movement row
    // binds the produced journal, so the bridge runs before the fold.
    let inventory_account = rows::account_number_of(tx, &item.inventory_account_id)
        .await?
        .ok_or_else(|| {
            InventoryError::dependency(format!("account_missing:{}", item.inventory_account_id))
        })?;
    let kind = if spec.is_return {
        MovementKind::ReturnReceipt
    } else {
        MovementKind::Receipt
    };
    let journal = stock::commit_movement_journal(
        tx,
        inv,
        spec.book_id,
        &spec.accounting_date,
        &format!(
            "inventory {} {} @ {}",
            kind.as_str(),
            item.sku,
            spec.warehouse_id
        ),
        &inventory_account,
        &spec.offset_account_number,
        &value,
        &digest::journal_key("receipt", spec.slot),
    )
    .await?;

    let (movement, balance) = stock::apply_movement(
        tx,
        ctx,
        inv,
        &balance,
        MovementPlan {
            kind,
            adjustment_kind: None,
            qty_delta: qty,
            value_delta: value,
            unit_cost,
            accounting_date: spec.accounting_date,
            book_id: Some(spec.book_id),
            journal_id: journal.as_ref().map(|(id, _)| *id),
            reservation_id: None,
            transfer_id: None,
            source_movement_id: spec.source_movement_id,
            source_document_id: spec.source_document_id,
            source_line_id: spec.source_line_id,
            costing_policy_id: policy.policy_id,
            slot: digest::movement_slot(spec.slot),
        },
    )
    .await?;
    Ok(MovementOutcome {
        movement,
        balance,
        journal,
        reservation: None,
    })
}

/// `inventory.issue` — remove stock at the layer's weighted average and
/// post COGS (DR cogs / CR inventory). `is_return` is the inbound
/// counterpart: issued goods coming back into stock fold in at the
/// layer's average (DR inventory / CR `offset_account_number`) — no
/// availability bound, no reservation draw. A draw that exceeds
/// available stock fails BEFORE any write; a backdated movement
/// rejects under the guard.
pub async fn issue(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &IssueSpec,
) -> Result<MovementOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    let item = stock::resolve_item(tx, &entity_id, &spec.item_id).await?;
    let (_warehouse, location) = stock::resolve_stock_site(
        tx,
        &entity_id,
        &spec.warehouse_id,
        spec.location_id.as_ref(),
    )
    .await?;
    let policy = stock::resolve_costing_policy(tx, &entity_id, &spec.book_id).await?;
    let qty = stock::base_qty(tx, &item, spec.qty, spec.uom.as_deref()).await?;

    // Stock tier, in order: balance row, then the reservation it draws on.
    let balance = stock::lock_balance(
        tx,
        &entity_id,
        &item.item_id,
        &spec.warehouse_id,
        &location.location_id,
    )
    .await?;
    stock::check_backdate(tx, &balance, &spec.accounting_date).await?;

    let kind = if spec.is_return {
        MovementKind::ReturnIssue
    } else {
        MovementKind::Issue
    };
    let reservation = match spec.reservation_id {
        Some(_) if spec.is_return => {
            return Err(InventoryError::forbidden("return_issue_reservation"));
        }
        Some(rid) => {
            let r = rows::get_reservation_for_update(tx, &entity_id, &rid)
                .await?
                .ok_or_else(|| InventoryError::not_found("inv_reservations", rid))?;
            if r.item_id != item.item_id
                || r.warehouse_id != spec.warehouse_id
                || r.location_id != location.location_id
            {
                return Err(InventoryError::forbidden(format!(
                    "reservation_resource_mismatch:{rid}"
                )));
            }
            if r.state != ReservationState::Active {
                return Err(InventoryError::forbidden(format!(
                    "reservation_not_active:{}:{}",
                    rid,
                    r.state.as_str()
                )));
            }
            Some(r)
        }
        None => None,
    };

    // Availability: an earmarked draw is bounded by the reservation's
    // outstanding (which the `reserved <= physical` invariant keeps
    // inside physical); an unreserved draw is bounded by
    // `physical - reserved`. A `RETURN_ISSUE` is INBOUND — goods come
    // back into stock — so no availability bound applies.
    let avg = stock::average_cost(balance.value, balance.qty_physical)?;
    let cost = if spec.is_return {
        stock::inbound_value(qty, avg)?
    } else {
        let ceiling = match &reservation {
            Some(r) => r.qty_outstanding.min(balance.qty_physical),
            None => balance.available(),
        };
        if qty > ceiling {
            return Err(InventoryError::insufficient_residual(format!(
                "insufficient_available:{}:{}:have={}:need={}",
                item.item_id, spec.warehouse_id, ceiling, qty
            )));
        }
        stock::outbound_cost(qty, balance.qty_physical, balance.value)?
    };

    let inventory_account = rows::account_number_of(tx, &item.inventory_account_id)
        .await?
        .ok_or_else(|| {
            InventoryError::dependency(format!("account_missing:{}", item.inventory_account_id))
        })?;
    // ISSUE posts COGS (DR cogs / CR inventory); RETURN_ISSUE restores
    // stock (DR inventory / CR offset).
    let (debit_account, credit_account) = if spec.is_return {
        let offset = spec
            .offset_account_number
            .clone()
            .ok_or_else(|| InventoryError::forbidden("return_issue_offset_required"))?;
        (inventory_account.clone(), offset)
    } else {
        let cogs = rows::account_number_of(tx, &item.cogs_account_id)
            .await?
            .ok_or_else(|| {
                InventoryError::dependency(format!("account_missing:{}", item.cogs_account_id))
            })?;
        (cogs, inventory_account.clone())
    };
    let (qty_delta, value_delta) = if spec.is_return {
        (qty, cost)
    } else {
        (-qty, -cost)
    };
    let journal = stock::commit_movement_journal(
        tx,
        inv,
        spec.book_id,
        &spec.accounting_date,
        &format!(
            "inventory {} {} @ {}",
            kind.as_str(),
            item.sku,
            spec.warehouse_id
        ),
        &debit_account,
        &credit_account,
        &cost,
        &digest::journal_key("issue", spec.slot),
    )
    .await?;

    let (movement, mut next) = stock::apply_movement(
        tx,
        ctx,
        inv,
        &balance,
        MovementPlan {
            kind,
            adjustment_kind: None,
            qty_delta,
            value_delta,
            unit_cost: avg,
            accounting_date: spec.accounting_date,
            book_id: Some(spec.book_id),
            journal_id: journal.as_ref().map(|(id, _)| *id),
            reservation_id: spec.reservation_id,
            transfer_id: None,
            source_movement_id: None,
            source_document_id: spec.source_document_id,
            source_line_id: spec.source_line_id,
            costing_policy_id: policy.policy_id,
            slot: digest::movement_slot(spec.slot),
        },
    )
    .await?;

    // Consume the earmark: outstanding and the balance's reserved bucket
    // drop together; a drained reservation turns CONSUMED.
    let reservation = match reservation {
        Some(mut r) => {
            r.qty_outstanding = (r.qty_outstanding - qty).max(Decimal::ZERO);
            r.row_version += 1;
            let consumed = r.qty_outstanding.is_zero();
            if consumed {
                r.state = ReservationState::Consumed;
                rows::update_reservation(tx, &r, Some(&inv.command_id)).await?;
            } else {
                rows::update_reservation(tx, &r, None).await?;
            }
            rows::insert_reservation_event(
                tx,
                &digest::reservation_event_identity(
                    &inv.command_id,
                    &digest::reservation_event_slot(spec.slot),
                ),
                &entity_id,
                &r.reservation_id,
                ReservationEventKind::Consumed,
                &qty,
                &inv.command_id,
            )
            .await?;
            next.qty_reserved -= qty;
            next.row_version += 1;
            rows::update_balance(tx, &next).await?;
            Some(r)
        }
        None => None,
    };

    Ok(MovementOutcome {
        movement,
        balance: next,
        journal,
        reservation,
    })
}

/// The longest reason an adjustment carries.
const REASON_MAX_CHARS: usize = 200;

/// An adjustment's reason as it is recorded: trimmed, non-empty, at most
/// [`REASON_MAX_CHARS`] characters, with no control characters.
fn clean_reason(reason: Option<&str>) -> Result<Option<String>, InventoryError> {
    let Some(raw) = reason else {
        return Ok(None);
    };
    let reason = raw.trim();
    if reason.is_empty() {
        return Err(InventoryError::forbidden("reason_empty"));
    }
    if reason.chars().count() > REASON_MAX_CHARS {
        return Err(InventoryError::forbidden("reason_too_long"));
    }
    if reason.chars().any(char::is_control) {
        return Err(InventoryError::forbidden("reason_invalid"));
    }
    Ok(Some(reason.to_string()))
}

/// `inventory.adjust` — the landed-cost / stock-take correction. The
/// fold is deterministic per kind:
/// - `QTY`: `qty_delta` at the current layer average (the layer's unit
///   cost is preserved — a stock-take that finds stock adds it at the
///   running average, a shrink removes at it).
/// - `VALUE`: explicit `value_delta` at unchanged quantity (landed
///   cost) — moves the average.
/// - `QTY_AND_VALUE`: both explicit deltas verbatim.
///
/// The journal carries the signed value against the caller's
/// `offset_account_number`; a zero value delta posts nothing.
pub async fn adjust(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &AdjustmentSpec,
) -> Result<MovementOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    let reason = clean_reason(spec.reason.as_deref())?;
    let item = stock::resolve_item(tx, &entity_id, &spec.item_id).await?;
    let (_warehouse, location) = stock::resolve_stock_site(
        tx,
        &entity_id,
        &spec.warehouse_id,
        spec.location_id.as_ref(),
    )
    .await?;
    let policy = stock::resolve_costing_policy(tx, &entity_id, &spec.book_id).await?;

    let balance = stock::lock_balance(
        tx,
        &entity_id,
        &item.item_id,
        &spec.warehouse_id,
        &location.location_id,
    )
    .await?;
    if let Some(expected) = spec.expected_balance_version {
        if expected != balance.row_version {
            return Err(InventoryError::stale_count(
                item.item_id,
                spec.warehouse_id,
                expected,
                balance.row_version,
            ));
        }
    }
    stock::check_backdate(tx, &balance, &spec.accounting_date).await?;

    // Landed-cost lineage: the attached source movement must exist, be
    // the same item, and be an inbound fold — an adjustment corrects a
    // fold, it never reprices it.
    if let Some(mid) = spec.source_movement_id {
        let src = rows::get_movement(tx, &entity_id, &mid)
            .await?
            .ok_or_else(|| InventoryError::not_found("inv_stock_movements", mid))?;
        if src.item_id != item.item_id {
            return Err(InventoryError::forbidden(format!(
                "adjustment_item_mismatch:{mid}"
            )));
        }
        if src.kind.is_priced_outbound() {
            return Err(InventoryError::forbidden(format!(
                "adjustment_source_outbound:{mid}"
            )));
        }
    }

    let avg = stock::average_cost(balance.value, balance.qty_physical)?;
    let (qty_delta, value_delta) = match spec.kind {
        AdjustmentKind::Qty => {
            if spec.value_delta.is_some() {
                return Err(InventoryError::forbidden("value_delta_implicit"));
            }
            let q = spec
                .qty_delta
                .ok_or_else(|| InventoryError::forbidden("qty_delta_required"))?;
            if q.is_zero() {
                return Err(InventoryError::forbidden("qty_delta_zero"));
            }
            quantity_check(&q)?;
            let v = if q.is_sign_positive() {
                stock::round_money(
                    q.checked_mul(avg)
                        .ok_or_else(|| InventoryError::dependency("adjust_cost_overflow"))?,
                )
            } else {
                // Removing at the running average — the full-draw dust
                // rule applies (draining to zero clears all value).
                let draw = -q;
                if draw > balance.qty_physical {
                    return Err(InventoryError::insufficient_residual(format!(
                        "insufficient_physical:{}:{}:have={}:need={}",
                        item.item_id, spec.warehouse_id, balance.qty_physical, draw
                    )));
                }
                -stock::outbound_cost(draw, balance.qty_physical, balance.value)?
            };
            (q, v)
        }
        AdjustmentKind::Value => {
            let v = spec
                .value_delta
                .ok_or_else(|| InventoryError::forbidden("value_delta_required"))?;
            if spec.qty_delta.is_some() {
                return Err(InventoryError::forbidden("qty_delta_implicit"));
            }
            if v.is_zero() {
                return Err(InventoryError::forbidden("value_delta_zero"));
            }
            if v.normalize().scale() > 4 {
                return Err(InventoryError::forbidden("value_delta_scale"));
            }
            (Decimal::ZERO, v)
        }
        AdjustmentKind::QtyAndValue => {
            let q = spec
                .qty_delta
                .ok_or_else(|| InventoryError::forbidden("qty_delta_required"))?;
            if q.is_zero() {
                return Err(InventoryError::forbidden("qty_delta_zero"));
            }
            quantity_check(&q)?;
            let v = spec
                .value_delta
                .ok_or_else(|| InventoryError::forbidden("value_delta_required"))?;
            if v.normalize().scale() > 4 {
                return Err(InventoryError::forbidden("value_delta_scale"));
            }
            if q.is_sign_negative() && -q > balance.qty_physical {
                return Err(InventoryError::insufficient_residual(format!(
                    "insufficient_physical:{}:{}:have={}:need={}",
                    item.item_id, spec.warehouse_id, balance.qty_physical, -q
                )));
            }
            (q, v)
        }
    };
    // Reserved stock is earmarked for a demand and cannot be written off or
    // counted away: the same ceiling an unreserved issue has, refused in
    // words instead of by the balance CHECK.
    if qty_delta.is_sign_negative() && -qty_delta > balance.available() {
        return Err(InventoryError::insufficient_residual(format!(
            "insufficient_available:{}:{}:have={}:need={}",
            item.item_id,
            spec.warehouse_id,
            balance.available(),
            -qty_delta
        )));
    }

    let inventory_account = rows::account_number_of(tx, &item.inventory_account_id)
        .await?
        .ok_or_else(|| {
            InventoryError::dependency(format!("account_missing:{}", item.inventory_account_id))
        })?;
    // Positive value: DR inventory / CR offset; negative: the mirror —
    // the journal always carries the absolute amount on the right side.
    let (debit, credit) = if value_delta.is_sign_negative() {
        (&spec.offset_account_number, &inventory_account)
    } else {
        (&inventory_account, &spec.offset_account_number)
    };
    let journal = stock::commit_movement_journal(
        tx,
        inv,
        spec.book_id,
        &spec.accounting_date,
        &match &reason {
            Some(why) => format!(
                "inventory ADJUST:{} {} @ {}: {why}",
                spec.kind.as_str(),
                item.sku,
                spec.warehouse_id
            ),
            None => format!(
                "inventory ADJUST:{} {} @ {}",
                spec.kind.as_str(),
                item.sku,
                spec.warehouse_id
            ),
        },
        debit,
        credit,
        &value_delta,
        &digest::journal_key("adjust", spec.slot),
    )
    .await?;

    let (movement, next) = stock::apply_movement(
        tx,
        ctx,
        inv,
        &balance,
        MovementPlan {
            kind: MovementKind::Adjust,
            adjustment_kind: Some(spec.kind),
            qty_delta,
            value_delta,
            unit_cost: if qty_delta.is_zero() {
                avg
            } else {
                // The fold's own cost basis for lineage; apply_movement
                // stamps the POST-fold average on the layer row. Signs
                // cancel — qty and value deltas share direction except
                // counter-signed folds, which clamp to zero.
                value_delta
                    .checked_div(qty_delta)
                    .unwrap_or(avg)
                    .abs()
                    .round_dp_with_strategy(8, RoundingStrategy::MidpointNearestEven)
            },
            accounting_date: spec.accounting_date,
            book_id: Some(spec.book_id),
            journal_id: journal.as_ref().map(|(id, _)| *id),
            reservation_id: None,
            transfer_id: None,
            source_movement_id: spec.source_movement_id,
            source_document_id: spec.source_document_id,
            source_line_id: None,
            costing_policy_id: policy.policy_id,
            slot: digest::movement_slot(spec.slot),
        },
    )
    .await?;
    Ok(MovementOutcome {
        movement,
        balance: next,
        journal,
        reservation: None,
    })
}

/// An explicit value to fold in: not negative and on the money grid (we never
/// round a caller's declared value).
fn exact_value_of(raw: Decimal) -> Result<Decimal, InventoryError> {
    if raw.is_sign_negative() {
        return Err(InventoryError::forbidden("exact_value_negative"));
    }
    if raw.normalize().scale() > 4 {
        return Err(InventoryError::forbidden("exact_value_scale"));
    }
    Ok(raw)
}

/// A lineage reference must name an existing movement of the same item in
/// this entity; a movement of another entity is the same `not_found` as an
/// unknown one.
async fn check_source_movement(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item: &Item,
    movement_id: &Uuid,
) -> Result<(), InventoryError> {
    let source = rows::get_movement(tx, entity_id, movement_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_stock_movements", movement_id))?;
    if source.item_id != item.item_id {
        return Err(InventoryError::forbidden(format!(
            "source_movement_item_mismatch:{movement_id}"
        )));
    }
    Ok(())
}

/// Goods sent back to a vendor: stock leaves at its cost, GRNI is debited at
/// the return line's purchase-order value and the difference posts to
/// `difference_account_number`, in one balanced journal. The movement is a
/// `VENDOR_RETURN` `(-qty, -cost)`, so turnaround never counts it as cost of
/// goods sold.
///
/// Bounded by `physical - reserved` (`insufficient_available`) and the
/// backdate guard, like an unreserved issue; a draw that empties the balance
/// takes the whole remaining value.
pub async fn vendor_return(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &VendorReturnSpec,
) -> Result<MovementOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    let item = stock::resolve_item(tx, &entity_id, &spec.item_id).await?;
    let (_warehouse, location) = stock::resolve_stock_site(
        tx,
        &entity_id,
        &spec.warehouse_id,
        spec.location_id.as_ref(),
    )
    .await?;
    let policy = stock::resolve_costing_policy(tx, &entity_id, &spec.book_id).await?;
    let qty = stock::base_qty(tx, &item, spec.qty, spec.uom.as_deref()).await?;
    let grni_value = exact_value_of(spec.grni_value)?;
    if let Some(mid) = spec.source_movement_id {
        check_source_movement(tx, &entity_id, &item, &mid).await?;
    }

    let balance = stock::lock_balance(
        tx,
        &entity_id,
        &item.item_id,
        &spec.warehouse_id,
        &location.location_id,
    )
    .await?;
    stock::check_backdate(tx, &balance, &spec.accounting_date).await?;

    let ceiling = balance.available();
    if qty > ceiling {
        return Err(InventoryError::insufficient_residual(format!(
            "insufficient_available:{}:{}:have={}:need={}",
            item.item_id, spec.warehouse_id, ceiling, qty
        )));
    }
    let avg = stock::average_cost(balance.value, balance.qty_physical)?;
    let cost = stock::outbound_cost(qty, balance.qty_physical, balance.value)?;

    let inventory_account = rows::account_number_of(tx, &item.inventory_account_id)
        .await?
        .ok_or_else(|| {
            InventoryError::dependency(format!("account_missing:{}", item.inventory_account_id))
        })?;
    // DR GRNI at the order value, CR inventory at cost; the difference goes
    // to the adjustment account on whichever side balances the entry.
    let difference = grni_value - cost;
    let journal = stock::commit_journal_lines(
        tx,
        inv,
        spec.book_id,
        &spec.accounting_date,
        &format!(
            "inventory VENDOR_RETURN {} @ {}",
            item.sku, spec.warehouse_id
        ),
        &[
            (&spec.grni_account_number, grni_value, Decimal::ZERO),
            (&inventory_account, Decimal::ZERO, cost),
            (
                &spec.difference_account_number,
                (-difference).max(Decimal::ZERO),
                difference.max(Decimal::ZERO),
            ),
        ],
        &digest::journal_key("vendor-return", spec.slot),
    )
    .await?;

    let (movement, next) = stock::apply_movement(
        tx,
        ctx,
        inv,
        &balance,
        MovementPlan {
            kind: MovementKind::VendorReturn,
            adjustment_kind: None,
            qty_delta: -qty,
            value_delta: -cost,
            unit_cost: avg,
            accounting_date: spec.accounting_date,
            book_id: Some(spec.book_id),
            journal_id: journal.as_ref().map(|(id, _)| *id),
            reservation_id: None,
            transfer_id: None,
            source_movement_id: spec.source_movement_id,
            source_document_id: spec.source_document_id,
            source_line_id: spec.source_line_id,
            costing_policy_id: policy.policy_id,
            slot: digest::movement_slot(spec.slot),
        },
    )
    .await?;
    Ok(MovementOutcome {
        movement,
        balance: next,
        journal,
        reservation: None,
    })
}

/// Quantity validation through the contract value type (bound +
/// scale-8); adjustments also sign the delta, so `Quantity::new`'s
/// non-negative rule is checked on the absolute value.
fn quantity_check(q: &Decimal) -> Result<(), InventoryError> {
    crate::finance::context::Quantity::new(q.abs()).map_err(InventoryError::from)?;
    if q.normalize().scale() > 8 {
        return Err(InventoryError::forbidden("qty_delta_scale"));
    }
    Ok(())
}
