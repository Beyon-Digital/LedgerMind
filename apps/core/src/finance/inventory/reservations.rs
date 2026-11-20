//! The reservation commands — `inventory.reserve` earmarks available
//! stock (`qty <= physical - reserved` under the balance lock, so an
//! over-allocating reservation fails deterministically) and
//! `inventory.reservation.release` frees part or all of an earmark.
//! Neither posts a journal; both move `qty_reserved` on the balance and
//! append reservation events — the availability ledger is auditable
//! without touching the movement spine.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

use super::digest;
use super::error::InventoryError;
use super::rows;
use super::stock;
use super::types::*;

/// `inventory.reserve` outcome — the reservation row + post-write
/// balance.
pub struct ReserveOutcome {
    pub reservation: Reservation,
    pub balance: StockBalance,
}

/// `inventory.reserve` — earmark `qty` of `available` for the demand
/// (source document / expiry optional). Fails
/// `reservation_overallocate` when `qty > physical - reserved` — under
/// the balance `FOR UPDATE`, so two racing reserves cannot both pass.
pub async fn reserve(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReserveSpec,
) -> Result<ReserveOutcome, InventoryError> {
    reserve_at(tx, ctx, inv, spec, 0).await
}

/// `reserve` for line `slot` of a command that earmarks stock for several
/// lines (a sales order confirm). Slot 0 derives the ids `reserve` always did;
/// each further slot gets its own reservation and event identity.
pub async fn reserve_at(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReserveSpec,
    slot: u32,
) -> Result<ReserveOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    let item = stock::resolve_item(tx, &entity_id, &spec.item_id).await?;
    let (_warehouse, location) = stock::resolve_stock_site(
        tx,
        &entity_id,
        &spec.warehouse_id,
        spec.location_id.as_ref(),
    )
    .await?;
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
        &spec.warehouse_id,
        &location.location_id,
    )
    .await?;
    if qty > balance.available() {
        return Err(InventoryError::insufficient_residual(format!(
            "reservation_overallocate:{}:{}:available={}:need={}",
            item.item_id,
            spec.warehouse_id,
            balance.available(),
            qty
        )));
    }

    let reservation = Reservation {
        reservation_id: digest::reservation_identity(
            &inv.command_id,
            &digest::reservation_slot(slot),
        ),
        entity_id,
        item_id: item.item_id,
        warehouse_id: spec.warehouse_id,
        location_id: location.location_id,
        source_document_id: spec.source_document_id,
        qty_initial: qty,
        qty_outstanding: qty,
        state: ReservationState::Active,
        expires_on: spec.expires_on,
        row_version: 0,
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    };
    rows::insert_reservation(tx, &reservation, &inv.command_id).await?;
    rows::insert_reservation_event(
        tx,
        &digest::reservation_event_identity(
            &inv.command_id,
            &digest::reservation_event_slot(Some(slot)),
        ),
        &entity_id,
        &reservation.reservation_id,
        ReservationEventKind::Created,
        &qty,
        &inv.command_id,
    )
    .await?;

    let mut next = balance;
    next.qty_reserved += qty;
    next.row_version += 1;
    rows::update_balance(tx, &next).await?;
    Ok(ReserveOutcome {
        reservation,
        balance: next,
    })
}

/// `inventory.reservation.release` outcome.
pub struct ReleaseOutcome {
    pub reservation: Reservation,
    pub balance: StockBalance,
}

/// `inventory.reservation.release` — free `qty` of the earmark (`None`
/// releases the whole outstanding). A partial release keeps the
/// reservation ACTIVE with a smaller outstanding; a drain lands
/// RELEASED with the close stamp.
pub async fn release(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReleaseReservationSpec,
) -> Result<ReleaseOutcome, InventoryError> {
    release_at(tx, ctx, inv, spec, 0).await
}

/// `release` for the `slot`-th release of a command that frees several
/// reservations (a sales order cancel or close). Slot 0 derives the event id
/// `release` always did.
pub async fn release_at(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReleaseReservationSpec,
    slot: u32,
) -> Result<ReleaseOutcome, InventoryError> {
    let entity_id = ctx.entity_id();
    // Learn the resource, lock the balance first, then re-read the
    // reservation FOR UPDATE — the consistent order (balance →
    // reservation) this lane uses everywhere.
    let probe = rows::get_reservation(tx, &entity_id, &spec.reservation_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_reservations", spec.reservation_id))?;
    let balance = stock::lock_balance(
        tx,
        &entity_id,
        &probe.item_id,
        &probe.warehouse_id,
        &probe.location_id,
    )
    .await?;
    let r = rows::get_reservation_for_update(tx, &entity_id, &spec.reservation_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_reservations", spec.reservation_id))?;
    if r.state != ReservationState::Active {
        return Err(InventoryError::forbidden(format!(
            "reservation_not_active:{}:{}",
            r.reservation_id,
            r.state.as_str()
        )));
    }
    let qty = match spec.qty {
        Some(q) => {
            crate::finance::context::Quantity::new(q).map_err(InventoryError::from)?;
            if q <= Decimal::ZERO {
                return Err(InventoryError::forbidden("qty_not_positive"));
            }
            q
        }
        None => r.qty_outstanding,
    };
    if qty > r.qty_outstanding {
        return Err(InventoryError::insufficient_residual(format!(
            "release_exceeds_outstanding:{}:outstanding={}:need={}",
            r.reservation_id, r.qty_outstanding, qty
        )));
    }

    let mut next_r = r;
    next_r.qty_outstanding -= qty;
    next_r.row_version += 1;
    let drained = next_r.qty_outstanding.is_zero();
    if drained {
        next_r.state = ReservationState::Released;
        rows::update_reservation(tx, &next_r, Some(&inv.command_id)).await?;
    } else {
        rows::update_reservation(tx, &next_r, None).await?;
    }
    rows::insert_reservation_event(
        tx,
        &digest::reservation_event_identity(
            &inv.command_id,
            &digest::reservation_event_slot(Some(slot)),
        ),
        &entity_id,
        &next_r.reservation_id,
        ReservationEventKind::Released,
        &qty,
        &inv.command_id,
    )
    .await?;

    let mut next = balance;
    next.qty_reserved -= qty;
    next.row_version += 1;
    rows::update_balance(tx, &next).await?;
    Ok(ReleaseOutcome {
        reservation: next_r,
        balance: next,
    })
}
