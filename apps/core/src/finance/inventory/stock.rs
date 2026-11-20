//! The stock engine — the fold semantics every movement shares.
//!
//! Order of operations inside a movement handler (the contract lock
//! order the UoW already started — authorization fence → receipt →
//! `FOR SHARE` period guards — is preserved and never inverted):
//!
//! 1. entity profile lock (business-aggregate tier) for posting commands
//!    — mirrors the bridge's own `record_first_posting` /
//!    `lock_profile_key_share` so the profile is always taken before any
//!    stock row;
//! 2. resource resolution (item active, warehouse/location active and
//!    entity-confined, active costing policy bound to the book);
//! 3. `FOR UPDATE` on the stock balance row — the stock tier, taken in
//!    sorted (item, warehouse, location) order by commands that touch
//!    several;
//! 4. the backdate guard — a movement dated before the latest priced
//!    outbound on the same balance resource rejects instead of silently
//!    repricing posted COGS;
//! 5. the fold — signed qty/value deltas into the weighted-average
//!    layer, non-negative invariants enforced BEFORE any write;
//! 6. the journal through `posting::bridge::run` (account/balance tier);
//! 7. movement + layer rows (append-only) and the balance update.
//!
//! Weighted-average math: the layer is (qty, value) per balance
//! resource. Inbound folds add at their own cost basis; outbound folds
//! remove `round4(qty × value/physical)` — and a draw that empties the
//! layer removes the WHOLE remaining value (no dust). All arithmetic is
//! `Decimal` — no binary floats anywhere.

use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{self, AccountingDate, Quantity};

use super::digest;
use super::error::InventoryError;
use super::lock_trace::{self, LockEvent};
use super::posting;
use super::rows;
use super::types::*;

/// Money rounding — the locked scale-4 midpoint-nearest-even.
pub fn round_money(d: Decimal) -> Decimal {
    d.round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven)
}

/// The running weighted-average unit cost of a layer state.
/// `value/physical` in exact `Decimal` terms (scale-28 division headroom
/// covers the (28,4)/(28,8) ratio); zero when the layer is empty.
pub fn average_cost(value: Decimal, qty: Decimal) -> Result<Decimal, InventoryError> {
    if qty.is_zero() {
        return Ok(Decimal::ZERO);
    }
    let avg = value
        .checked_div(qty)
        .ok_or_else(|| InventoryError::dependency("average_cost_overflow"))?;
    Ok(avg.round_dp_with_strategy(8, RoundingStrategy::MidpointNearestEven))
}

/// The value an outbound fold of `qty` removes from a layer of
/// `(physical, value)`: `round4(qty × avg)` — and a draw that empties
/// the layer removes the whole remaining value, so no rounding dust is
/// left behind.
pub fn outbound_cost(
    qty: Decimal,
    physical: Decimal,
    value: Decimal,
) -> Result<Decimal, InventoryError> {
    debug_assert!(qty > Decimal::ZERO && qty <= physical);
    if qty == physical {
        return Ok(value);
    }
    let avg = value
        .checked_div(physical)
        .ok_or_else(|| InventoryError::dependency("average_cost_overflow"))?;
    let extended = qty
        .checked_mul(avg)
        .ok_or_else(|| InventoryError::dependency("cost_overflow"))?;
    Ok(round_money(extended))
}

/// The value an inbound fold adds for `qty` at `unit_cost`:
/// `round4(qty × unit_cost)` — same shape the context's `UnitPrice::extended`
/// produces (midpoint-nearest-even), with the exact residual tracked on
/// the movement's result payload.
pub fn inbound_value(qty: Decimal, unit_cost: Decimal) -> Result<Decimal, InventoryError> {
    let extended = qty
        .checked_mul(unit_cost)
        .ok_or_else(|| InventoryError::dependency("receipt_value_overflow"))?;
    Ok(round_money(extended))
}

/// Resolve the movement's `uom` into base-UOM quantity — exact, never
/// rounded (a conversion that cannot land exactly on the scale-8 grid
/// is refused, not approximated).
pub async fn base_qty(
    tx: &DatabaseTransaction,
    item: &Item,
    qty: Decimal,
    uom: Option<&str>,
) -> Result<Decimal, InventoryError> {
    // Scale/bound validation through the contract Quantity value.
    Quantity::new(qty).map_err(InventoryError::from)?;
    if qty <= Decimal::ZERO {
        return Err(InventoryError::forbidden("qty_not_positive"));
    }
    let per_base = match uom {
        None => Decimal::ONE,
        Some(u) => rows::uom_per_base(tx, item, &normalize_uom(u))
            .await?
            .ok_or_else(|| {
                InventoryError::not_found(
                    "inv_item_uom_conversions",
                    format!("{}:{u}", item.item_id),
                )
            })?,
    };
    let exact = qty
        .checked_mul(per_base)
        .ok_or_else(|| InventoryError::dependency("qty_conversion_overflow"))?;
    let normalized = exact.normalize();
    if normalized.scale() > 8 {
        return Err(InventoryError::forbidden("qty_not_exact_in_base_uom"));
    }
    Ok(normalized)
}

/// Normalize a caller-facing code/uom token — uppercase + trim so the
/// stored vocab stays canonical.
pub fn normalize_uom(uom: &str) -> String {
    uom.trim().to_uppercase()
}

/// Normalize a warehouse/location/sku code the same way.
pub fn normalize_code(code: &str) -> String {
    code.trim().to_uppercase()
}

/// Resolve the movement's balance resource: warehouse exists, is
/// entity-confined, and ACTIVE; the location is the named one or the
/// warehouse's default, entity-confined and ACTIVE.
pub async fn resolve_stock_site(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    warehouse_id: &Uuid,
    location_id: Option<&Uuid>,
) -> Result<(Warehouse, Location), InventoryError> {
    // Shared lock: a concurrent `inventory.warehouse.deactivate` waits for
    // this movement, and a movement that starts after it sees INACTIVE.
    let warehouse = rows::get_warehouse_for_share(tx, entity_id, warehouse_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_warehouses", warehouse_id))?;
    if warehouse.lifecycle != ResourceLifecycle::Active {
        return Err(InventoryError::forbidden(format!(
            "warehouse_inactive:{}",
            warehouse.warehouse_id
        )));
    }
    let location = match location_id {
        Some(lid) => {
            let loc = rows::get_location(tx, entity_id, lid)
                .await?
                .ok_or_else(|| InventoryError::not_found("inv_locations", lid))?;
            if loc.warehouse_id != warehouse.warehouse_id {
                return Err(InventoryError::forbidden(format!(
                    "location_warehouse_mismatch:{}",
                    lid
                )));
            }
            loc
        }
        None => rows::default_location(tx, entity_id, &warehouse.warehouse_id)
            .await?
            .ok_or_else(|| {
                InventoryError::dependency(format!(
                    "default_location_missing:{}",
                    warehouse.warehouse_id
                ))
            })?,
    };
    if location.lifecycle != ResourceLifecycle::Active {
        return Err(InventoryError::forbidden(format!(
            "location_inactive:{}",
            location.location_id
        )));
    }
    Ok((warehouse, location))
}

/// Resolve an ACTIVE, entity-confined item (plain read — item master
/// data is configuration the movement binds at execution time).
pub async fn resolve_item(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
) -> Result<Item, InventoryError> {
    let item = rows::get_item(tx, entity_id, item_id)
        .await?
        .ok_or_else(|| InventoryError::not_found("inv_items", item_id))?;
    if item.lifecycle != ResourceLifecycle::Active {
        return Err(InventoryError::forbidden(format!(
            "item_inactive:{item_id}"
        )));
    }
    Ok(item)
}

/// The ACTIVE weighted-average costing policy for (entity, book) —
/// every movement binds its policy row for lineage; a missing policy is
/// a dependency fault (`inventory.costing_policy.set` declares it).
pub async fn resolve_costing_policy(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    book_id: &Uuid,
) -> Result<CostingPolicy, InventoryError> {
    rows::active_costing_policy(tx, entity_id, book_id)
        .await?
        .ok_or_else(|| {
            InventoryError::dependency(format!("costing_policy_missing:{entity_id}:{book_id}"))
        })
}

/// The entity-profile lock for posting commands — identical predicate
/// to the posting bridge's own tier (first posting stamps, later ones
/// key-share), taken BEFORE any stock row so the aggregate tier always
/// precedes the stock tier.
pub async fn lock_profile_for_posting(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
) -> Result<(), InventoryError> {
    lock_trace::note(LockEvent::Profile {
        entity_id: *entity_id,
    });
    let profile = context::get_entity_profile(tx, *entity_id)
        .await?
        .ok_or_else(|| InventoryError::dependency("entity_profile_missing"))?;
    if profile.first_posted_at.is_none() {
        context::record_first_posting(tx, *entity_id).await?;
    } else {
        context::lock_profile_key_share(tx, *entity_id).await?;
    }
    Ok(())
}

/// Take the stock-tier lock: ensure the balance row exists, then read it
/// `FOR UPDATE`. Callers sort the (item, warehouse, location) tuples
/// when several are taken in one command.
pub async fn lock_balance(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    item_id: &Uuid,
    warehouse_id: &Uuid,
    location_id: &Uuid,
) -> Result<StockBalance, InventoryError> {
    lock_trace::note(LockEvent::Balance {
        item_id: *item_id,
        warehouse_id: *warehouse_id,
        location_id: *location_id,
    });
    rows::ensure_balance(tx, entity_id, item_id, warehouse_id, location_id).await?;
    rows::get_balance_for_update(tx, entity_id, item_id, warehouse_id, location_id).await
}

/// Take every stock-tier lock a multi-line command will need, in sorted
/// (item, warehouse, location) order and once per distinct key, before the
/// first journal. The per-line `lock_balance` inside each movement then
/// re-locks a row this transaction already holds and does not wait, so two
/// commands over the same stock in opposite line orders cannot deadlock.
pub async fn lock_balances_sorted(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    keys: &[(Uuid, Uuid, Uuid)],
) -> Result<Vec<StockBalance>, InventoryError> {
    let mut sorted = keys.to_vec();
    sorted.sort();
    sorted.dedup();
    let mut locked = Vec::with_capacity(sorted.len());
    for (item_id, warehouse_id, location_id) in &sorted {
        locked.push(lock_balance(tx, entity_id, item_id, warehouse_id, location_id).await?);
    }
    Ok(locked)
}

/// The backdate guard (§13.3): a movement dated strictly before the
/// latest priced outbound (ISSUE/RETURN_ISSUE/TRANSFER_OUT/VENDOR_RETURN) already
/// folded on this balance resource would retro-change that outbound's
/// weighted-average cost basis — i.e. silently mutate posted COGS.
/// Until a reviewed revaluation workflow exists, the lane REJECTS the
/// movement: `backdated_before_issue` is a hard refusal, not a casual
/// insert.
pub async fn check_backdate(
    tx: &DatabaseTransaction,
    balance: &StockBalance,
    accounting_date: &AccountingDate,
) -> Result<(), InventoryError> {
    let latest = rows::latest_priced_outbound_date(
        tx,
        &balance.entity_id,
        &balance.item_id,
        &balance.warehouse_id,
        &balance.location_id,
    )
    .await?;
    if let Some(latest) = latest {
        if accounting_date.naive() < latest.naive() {
            return Err(InventoryError::forbidden(format!(
                "backdated_before_issue:{}:{}",
                accounting_date.to_db_string(),
                latest.to_db_string()
            )));
        }
    }
    Ok(())
}

/// One fold of the movement plan into the locked balance. Computes the
/// post-fold layer state, enforces the non-negative invariants BEFORE
/// any write, appends the movement + valuation-layer rows, and bumps
/// the balance counters. Returns the persisted movement.
///
/// `qty_delta`/`value_delta` are signed; `unit_cost` is this movement's
/// own cost basis (the receipt's price, the layer's average on an
/// outbound, the transfer's shipped cost) — never repriced later.
pub async fn apply_movement(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    balance: &StockBalance,
    plan: MovementPlan,
) -> Result<(StockMovement, StockBalance), InventoryError> {
    let qty_after = balance
        .qty_physical
        .checked_add(plan.qty_delta)
        .ok_or_else(|| InventoryError::dependency("qty_after_overflow"))?;
    let value_after = balance
        .value
        .checked_add(plan.value_delta)
        .ok_or_else(|| InventoryError::dependency("value_after_overflow"))?;

    // The stock-policy invariant — enforced in code BEFORE the write so
    // the refusal is a typed error, with the CHECK constraints as the
    // backstop. `NON_NEGATIVE` is the only policy; physical and value
    // never go below zero.
    if qty_after < Decimal::ZERO {
        return Err(InventoryError::insufficient_residual(format!(
            "insufficient_physical:{}:{}:{}:have={}:need={}",
            balance.item_id,
            balance.warehouse_id,
            balance.location_id,
            balance.qty_physical,
            -plan.qty_delta
        )));
    }
    if value_after < Decimal::ZERO {
        // A value-only adjustment may not drive the layer negative; a
        // qty outbound's cost is computed to never exceed the layer.
        return Err(InventoryError::insufficient_residual(format!(
            "insufficient_value:{}:{}:{}:have={}:need={}",
            balance.item_id,
            balance.warehouse_id,
            balance.location_id,
            balance.value,
            -plan.value_delta
        )));
    }

    let seq = balance.last_movement_seq + 1;
    let unit_cost_after = average_cost(value_after, qty_after)?;
    let movement = StockMovement {
        movement_id: digest::movement_identity(&inv.command_id, &plan.slot),
        entity_id: ctx.entity_id(),
        item_id: balance.item_id,
        warehouse_id: balance.warehouse_id,
        location_id: balance.location_id,
        seq,
        kind: plan.kind,
        adjustment_kind: plan.adjustment_kind,
        qty_delta: plan.qty_delta,
        value_delta: plan.value_delta,
        unit_cost: plan.unit_cost,
        qty_after,
        value_after,
        accounting_date: plan.accounting_date,
        book_id: plan.book_id,
        journal_id: plan.journal_id,
        reservation_id: plan.reservation_id,
        transfer_id: plan.transfer_id,
        source_movement_id: plan.source_movement_id,
        source_document_id: plan.source_document_id,
        source_line_id: plan.source_line_id,
        costing_policy_id: plan.costing_policy_id,
        command_id: inv.command_id,
        created_at: chrono::Utc::now(),
    };
    rows::insert_movement(tx, &movement).await?;
    rows::insert_layer(
        tx,
        &digest::layer_identity(&movement.movement_id),
        &movement,
    )
    .await?;

    let mut next = balance.clone();
    next.qty_physical = qty_after;
    next.value = value_after;
    next.unit_cost = unit_cost_after;
    next.last_movement_seq = seq;
    next.row_version += 1;
    rows::update_balance(tx, &next).await?;
    Ok((movement, next))
}

/// What a movement folds. Built by the command handlers after the
/// balance row is locked.
pub struct MovementPlan {
    pub kind: MovementKind,
    pub adjustment_kind: Option<AdjustmentKind>,
    /// Signed quantity delta on the base UOM.
    pub qty_delta: Decimal,
    /// Signed value delta (money scale 4).
    pub value_delta: Decimal,
    /// This movement's own cost basis (scale ≤ 8).
    pub unit_cost: Decimal,
    pub accounting_date: AccountingDate,
    /// Set on posting kinds (the book whose journal carries the value).
    pub book_id: Option<Uuid>,
    /// The journal committed through the bridge for this fold.
    pub journal_id: Option<Uuid>,
    pub reservation_id: Option<Uuid>,
    pub transfer_id: Option<Uuid>,
    pub source_movement_id: Option<Uuid>,
    pub source_document_id: Option<Uuid>,
    pub source_line_id: Option<Uuid>,
    pub costing_policy_id: Uuid,
    /// The slot inside the command (`"movement:0"`, `"movement:1"`, ...)
    /// the deterministic `movement_id` derives from.
    pub slot: String,
}

/// The n-leg sibling of [`commit_movement_journal`]: commit a journal built
/// by `posting::multi_lines`. The legs must balance (checked here before the
/// bridge is called, and re-verified by it). An empty plan, or one whose legs
/// are all zero, posts nothing.
pub async fn commit_journal_lines(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: Uuid,
    accounting_date: &AccountingDate,
    description: &str,
    legs: &[(&str, Decimal, Decimal)],
    journal_key: &str,
) -> Result<Option<(Uuid, String)>, InventoryError> {
    let debits: Decimal = legs.iter().map(|(_, d, _)| *d).sum();
    let credits: Decimal = legs.iter().map(|(_, _, c)| *c).sum();
    if debits != credits {
        return Err(InventoryError::dependency("journal_unbalanced"));
    }
    let lines = posting::multi_lines(legs);
    if lines.is_empty() {
        return Ok(None);
    }
    posting::commit_journal(
        tx,
        inv,
        book_id,
        accounting_date,
        description,
        lines,
        journal_key,
    )
    .await
    .map(Some)
}

/// Commit the movement's journal through the bridge — the posting leg
/// for a non-zero `value`. Zero-value movements post nothing (the
/// deterministic zero-value rule): stock moves, the ledger does not.
#[allow(clippy::too_many_arguments)]
pub async fn commit_movement_journal(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: Uuid,
    accounting_date: &AccountingDate,
    description: &str,
    debit_account_number: &str,
    credit_account_number: &str,
    value: &Decimal,
    journal_key: &str,
) -> Result<Option<(Uuid, String)>, InventoryError> {
    if value.is_zero() {
        return Ok(None);
    }
    let lines = posting::movement_lines(debit_account_number, credit_account_number, value);
    posting::commit_journal(
        tx,
        inv,
        book_id,
        accounting_date,
        description,
        lines,
        journal_key,
    )
    .await
    .map(Some)
}
