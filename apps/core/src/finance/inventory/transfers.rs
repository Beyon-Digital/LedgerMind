//! The transfer commands — dispatch moves stock out of the origin
//! warehouse into transit, receive folds it into the destination layer
//! at the dispatch cost basis, and cancel returns whatever is still in
//! transit to the origin.
//!
//! Transfers post NO journal — a same-entity asset move changes which
//! warehouse holds the goods, never the ledger. The group-preservation
//! invariant is the lane's contract:
//!
//!   `physical(origin) + in_transit + physical(destination) = const`
//!
//! for both quantity AND value — dispatch removes `qty`/value at the
//! origin layer's weighted average into the transfer's in-transit
//! columns, receives fold the same `unit_cost` forward, and the final
//! leg takes the whole remaining value (no rounding dust).
//!
//! Lock order: the transfer row `FOR UPDATE` before the balance row it
//! folds into — every command that touches both takes them in that
//! order.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

use super::digest;
use super::error::InventoryError;
use super::rows;
use super::stock::{self, MovementPlan};
use super::types::*;

/// `inventory.transfer.dispatch` outcome.
pub struct DispatchOutcome {
    pub transfer: Transfer,
    pub movement: StockMovement,
    pub balance: StockBalance,
}

/// `inventory.transfer.dispatch` — outbound fold at the origin layer's
/// weighted average; the goods land in `inv_transfers` in-transit
/// (no destination fold yet).
pub async fn dispatch(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TransferDispatchSpec,
) -> Result<DispatchOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    let item = stock::resolve_item(tx, &entity_id, &spec.item_id).await?;
    let (_from_wh, from_loc) = stock::resolve_stock_site(
        tx,
        &entity_id,
        &spec.from_warehouse_id,
        spec.from_location_id.as_ref(),
    )
    .await?;
    let (_to_wh, to_loc) = stock::resolve_stock_site(
        tx,
        &entity_id,
        &spec.to_warehouse_id,
        spec.to_location_id.as_ref(),
    )
    .await?;
    if from_loc.location_id == to_loc.location_id {
        return Err(InventoryError::forbidden("transfer_same_location"));
    }
    let policy = stock::resolve_costing_policy(tx, &entity_id, &spec.book_id).await?;
    let qty = stock::base_qty(tx, &item, spec.qty, spec.uom.as_deref()).await?;
    if let Some(did) = spec.source_document_id {
        let doc = rows::get_source_document(tx, &entity_id, &did)
            .await?
            .ok_or_else(|| InventoryError::not_found("inv_source_documents", did))?;
        if doc.lifecycle != SourceDocumentLifecycle::Active {
            return Err(InventoryError::forbidden(format!(
                "source_document_archived:{did}"
            )));
        }
    }

    let balance = stock::lock_balance(
        tx,
        &entity_id,
        &item.item_id,
        &spec.from_warehouse_id,
        &from_loc.location_id,
    )
    .await?;
    stock::check_backdate(tx, &balance, &spec.dispatch_date).await?;
    // Dispatches draw available stock — an earmarked unit does not ship
    // out from under its reservation without releasing it first.
    if qty > balance.available() {
        return Err(InventoryError::insufficient_residual(format!(
            "insufficient_available:{}:{}:have={}:need={}",
            item.item_id,
            spec.from_warehouse_id,
            balance.available(),
            qty
        )));
    }

    let avg = stock::average_cost(balance.value, balance.qty_physical)?;
    let cost = stock::outbound_cost(qty, balance.qty_physical, balance.value)?;
    let transfer_id = digest::transfer_identity(&inv.command_id, "transfer:0");
    let movement_id = digest::movement_identity(&inv.command_id, "movement:0");

    let transfer = Transfer {
        transfer_id,
        entity_id,
        item_id: item.item_id,
        from_warehouse_id: spec.from_warehouse_id,
        from_location_id: from_loc.location_id,
        to_warehouse_id: spec.to_warehouse_id,
        to_location_id: to_loc.location_id,
        source_document_id: spec.source_document_id,
        qty_shipped: qty,
        qty_received: Decimal::ZERO,
        qty_returned: Decimal::ZERO,
        value_shipped: cost,
        value_received: Decimal::ZERO,
        unit_cost: avg,
        costing_policy_id: policy.policy_id,
        state: TransferState::InTransit,
        dispatch_date: spec.dispatch_date,
        row_version: 0,
    };

    let (movement, next) = stock::apply_movement(
        tx,
        ctx,
        inv,
        &balance,
        MovementPlan {
            kind: MovementKind::TransferOut,
            adjustment_kind: None,
            qty_delta: -qty,
            value_delta: -cost,
            unit_cost: avg,
            accounting_date: spec.dispatch_date,
            book_id: Some(spec.book_id),
            journal_id: None,
            reservation_id: None,
            transfer_id: Some(transfer_id),
            source_movement_id: None,
            source_document_id: spec.source_document_id,
            source_line_id: None,
            costing_policy_id: policy.policy_id,
            slot: "movement:0".into(),
        },
    )
    .await?;
    debug_assert_eq!(movement.movement_id, movement_id);
    rows::insert_transfer(tx, &transfer, &inv.command_id, &movement.movement_id).await?;
    Ok(DispatchOutcome {
        transfer,
        movement,
        balance: next,
    })
}

/// `inventory.transfer.receive` outcome.
pub struct ReceiveOutcome {
    pub transfer: Transfer,
    pub movement: StockMovement,
    pub balance: StockBalance,
}

/// `inventory.transfer.receive` — fold `qty` (default: all in-transit)
/// into the destination layer at the transfer's dispatch `unit_cost`.
/// The final leg takes the whole remaining in-transit value so the
/// group preserves value exactly.
pub async fn receive(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TransferReceiveSpec,
) -> Result<ReceiveOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    let transfer = rows::get_transfer_for_update(tx, &entity_id, &spec.transfer_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_transfers", spec.transfer_id))?;
    if transfer.state != TransferState::InTransit {
        return Err(InventoryError::forbidden(format!(
            "transfer_not_in_transit:{}:{}",
            transfer.transfer_id,
            transfer.state.as_str()
        )));
    }
    let in_transit = transfer.qty_in_transit();
    let qty = match spec.qty {
        Some(q) => {
            crate::finance::context::Quantity::new(q).map_err(InventoryError::from)?;
            if q <= Decimal::ZERO {
                return Err(InventoryError::forbidden("qty_not_positive"));
            }
            q
        }
        None => in_transit,
    };
    if qty > in_transit {
        return Err(InventoryError::insufficient_residual(format!(
            "receive_exceeds_in_transit:{}:in_transit={}:need={}",
            transfer.transfer_id, in_transit, qty
        )));
    }

    // The destination site is already resolved on the row. Existence +
    // confinement are re-checked, but lifecycle is deliberately NOT: the
    // goods were physically shipped — a deactivation must not strand
    // in-transit stock (the lane still refuses NEW dispatches to
    // inactive sites).
    let item = rows::get_item(tx, &entity_id, &transfer.item_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_items", transfer.item_id))?;
    let loc = rows::get_location(tx, &entity_id, &transfer.to_location_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_locations", transfer.to_location_id))?;
    if loc.warehouse_id != transfer.to_warehouse_id {
        return Err(InventoryError::dependency("transfer_destination_decode"));
    }

    let balance = stock::lock_balance(
        tx,
        &entity_id,
        &item.item_id,
        &transfer.to_warehouse_id,
        &loc.location_id,
    )
    .await?;
    stock::check_backdate(tx, &balance, &spec.receive_date).await?;

    let final_leg = qty == in_transit;
    let value = if final_leg {
        // Last piece takes everything still in transit — exact group
        // preservation, no dust.
        transfer.value_in_transit()
    } else {
        stock::round_money(
            qty.checked_mul(transfer.unit_cost)
                .ok_or_else(|| InventoryError::dependency("transfer_value_overflow"))?,
        )
    };

    let (movement, next) = stock::apply_movement(
        tx,
        ctx,
        inv,
        &balance,
        MovementPlan {
            kind: MovementKind::TransferIn,
            adjustment_kind: None,
            qty_delta: qty,
            value_delta: value,
            unit_cost: transfer.unit_cost,
            accounting_date: spec.receive_date,
            book_id: None,
            journal_id: None,
            reservation_id: None,
            transfer_id: Some(transfer.transfer_id),
            source_movement_id: None,
            source_document_id: transfer.source_document_id,
            source_line_id: None,
            costing_policy_id: transfer.costing_policy_id,
            slot: "movement:0".into(),
        },
    )
    .await?;

    let mut next_t = transfer;
    next_t.qty_received += qty;
    next_t.value_received += value;
    next_t.row_version += 1;
    if next_t.qty_in_transit().is_zero() {
        next_t.state = TransferState::Completed;
    }
    rows::update_transfer(tx, &next_t).await?;
    Ok(ReceiveOutcome {
        transfer: next_t,
        movement,
        balance: next,
    })
}

/// `inventory.transfer.cancel` outcome.
pub struct CancelOutcome {
    pub transfer: Transfer,
    pub movement: StockMovement,
    pub balance: StockBalance,
}

/// `inventory.transfer.cancel` — return all remaining in-transit
/// quantity to the ORIGIN layer at the dispatch cost basis (the value
/// fold is the whole remaining in-transit value). Partially received
/// stock stays received.
pub async fn cancel(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TransferCancelSpec,
) -> Result<CancelOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    let transfer = rows::get_transfer_for_update(tx, &entity_id, &spec.transfer_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_transfers", spec.transfer_id))?;
    if transfer.state != TransferState::InTransit {
        return Err(InventoryError::forbidden(format!(
            "transfer_not_in_transit:{}:{}",
            transfer.transfer_id,
            transfer.state.as_str()
        )));
    }
    let remaining = transfer.qty_in_transit();
    if remaining.is_zero() {
        return Err(InventoryError::forbidden("transfer_nothing_in_transit"));
    }
    // Same no-lifecycle rule as receive — the goods physically exist and
    // must land back at the origin regardless of deactivation.
    let item = rows::get_item(tx, &entity_id, &transfer.item_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_items", transfer.item_id))?;
    let loc = rows::get_location(tx, &entity_id, &transfer.from_location_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_locations", transfer.from_location_id))?;
    if loc.warehouse_id != transfer.from_warehouse_id {
        return Err(InventoryError::dependency("transfer_origin_decode"));
    }

    let balance = stock::lock_balance(
        tx,
        &entity_id,
        &item.item_id,
        &transfer.from_warehouse_id,
        &loc.location_id,
    )
    .await?;
    stock::check_backdate(tx, &balance, &spec.cancel_date).await?;

    let value = transfer.value_in_transit();
    let (movement, next) = stock::apply_movement(
        tx,
        ctx,
        inv,
        &balance,
        MovementPlan {
            kind: MovementKind::TransferIn,
            adjustment_kind: None,
            qty_delta: remaining,
            value_delta: value,
            unit_cost: transfer.unit_cost,
            accounting_date: spec.cancel_date,
            book_id: None,
            journal_id: None,
            reservation_id: None,
            transfer_id: Some(transfer.transfer_id),
            source_movement_id: None,
            source_document_id: transfer.source_document_id,
            source_line_id: None,
            costing_policy_id: transfer.costing_policy_id,
            slot: "movement:0".into(),
        },
    )
    .await?;

    let mut next_t = transfer;
    next_t.qty_returned += remaining;
    next_t.state = TransferState::Cancelled;
    next_t.row_version += 1;
    rows::update_transfer(tx, &next_t).await?;
    Ok(CancelOutcome {
        transfer: next_t,
        movement,
        balance: next,
    })
}
