//! The command surface of `finance::inventory` — every write is a typed
//! command through `uow::execute` (receipt + effects + audit + outbox in
//! the same tx). Commands that post a journal (receipt, issue, adjust)
//! declare `envelope.posting` so the UoW takes period guards in contract
//! order before the handler; reservation/transfer commands never post
//! (a same-entity asset move and an availability earmark change no
//! ledger facts).
//!
//! Capability mapping (the fixed §8.1 vocabulary — contract-impact
//! records the proposed `inventory:*` split):
//! - item/warehouse/location/policy/source-document writes → `entity:manage`
//! - receipt / issue / adjust (they post journals) → `journal:post`
//! - reserve / release / transfer.* (stock ops, no journal) → `journal:adjust`
//! - reads → `party:read`

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::error::InventoryError;
use super::master;
use super::movements;
use super::replenishment;
use super::reservations;
use super::rows;
use super::stock;
use super::transfers;
use super::types::*;

/// Command-type vocabulary (the `command_type` on receipts).
pub const OP_ITEM_CREATE: &str = "inventory.item.create";
pub const OP_ITEM_UPDATE: &str = "inventory.item.update";
pub const OP_WAREHOUSE_CREATE: &str = "inventory.warehouse.create";
pub const OP_WAREHOUSE_DEACTIVATE: &str = "inventory.warehouse.deactivate";
pub const OP_REPLENISHMENT_SET: &str = "inventory.replenishment.set";
pub const OP_LOCATION_CREATE: &str = "inventory.location.create";
pub const OP_POLICY_SET: &str = "inventory.costing_policy.set";
pub const OP_SOURCE_DOC_REGISTER: &str = "inventory.source_document.register";
pub const OP_RECEIPT: &str = "inventory.receipt";
pub const OP_ISSUE: &str = "inventory.issue";
pub const OP_ADJUST: &str = "inventory.adjust";
pub const OP_RESERVE: &str = "inventory.reserve";
pub const OP_RELEASE: &str = "inventory.reservation.release";
pub const OP_TRANSFER_DISPATCH: &str = "inventory.transfer.dispatch";
pub const OP_TRANSFER_RECEIVE: &str = "inventory.transfer.receive";
pub const OP_TRANSFER_CANCEL: &str = "inventory.transfer.cancel";

const EFFECT_ITEM: &str = "INV_ITEM";
const EFFECT_WAREHOUSE: &str = "INV_WAREHOUSE";
const EFFECT_LOCATION: &str = "INV_LOCATION";
const EFFECT_REPLENISHMENT: &str = "INV_REPLENISHMENT_RULE";
const EFFECT_POLICY: &str = "INV_COSTING_POLICY";
const EFFECT_SOURCE_DOC: &str = "INV_SOURCE_DOCUMENT";
const EFFECT_MOVEMENT: &str = "INV_MOVEMENT";
const EFFECT_BALANCE: &str = "INV_BALANCE";
const EFFECT_RESERVATION: &str = "INV_RESERVATION";
const EFFECT_TRANSFER: &str = "INV_TRANSFER";
const EFFECT_JOURNAL: &str = "BOOK_JOURNAL";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), InventoryError> {
    if !ctx.has_capability(cap) {
        return Err(InventoryError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
    posting: Option<PostingScope>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting,
    }
}

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn opt_u(v: Option<Uuid>) -> serde_json::Value {
    v.map(|u| u.to_string().into())
        .unwrap_or(serde_json::Value::Null)
}

fn movement_json(m: &StockMovement) -> serde_json::Value {
    serde_json::json!({
        "movement_id": m.movement_id.to_string(),
        "kind": m.kind.as_str(),
        "adjustment_kind": m.adjustment_kind.map(|k| k.as_str()),
        "item_id": m.item_id.to_string(),
        "warehouse_id": m.warehouse_id.to_string(),
        "location_id": m.location_id.to_string(),
        "seq": m.seq,
        "qty_delta": m.qty_delta.normalize().to_string(),
        "value_delta": crate::render::format_money(&m.value_delta),
        "unit_cost": format!("{:.8}", m.unit_cost),
        "qty_after": m.qty_after.normalize().to_string(),
        "value_after": crate::render::format_money(&m.value_after),
        "accounting_date": m.accounting_date.to_db_string(),
        "journal_id": opt_u(m.journal_id),
        "reservation_id": opt_u(m.reservation_id),
        "transfer_id": opt_u(m.transfer_id),
        "costing_policy_id": m.costing_policy_id.to_string(),
    })
}

fn balance_json(b: &StockBalance) -> serde_json::Value {
    serde_json::json!({
        "item_id": b.item_id.to_string(),
        "warehouse_id": b.warehouse_id.to_string(),
        "location_id": b.location_id.to_string(),
        "qty_physical": b.qty_physical.normalize().to_string(),
        "qty_reserved": b.qty_reserved.normalize().to_string(),
        "qty_available": b.available().normalize().to_string(),
        "value": crate::render::format_money(&b.value),
        "unit_cost": format!("{:.8}", b.unit_cost),
        "last_movement_seq": b.last_movement_seq,
    })
}

fn reservation_json(r: &Reservation) -> serde_json::Value {
    serde_json::json!({
        "reservation_id": r.reservation_id.to_string(),
        "item_id": r.item_id.to_string(),
        "warehouse_id": r.warehouse_id.to_string(),
        "location_id": r.location_id.to_string(),
        "qty_initial": r.qty_initial.normalize().to_string(),
        "qty_outstanding": r.qty_outstanding.normalize().to_string(),
        "state": r.state.as_str(),
        "expires_on": r.expires_on.map(|d| d.to_db_string()),
        "row_version": r.row_version,
    })
}

fn transfer_json(t: &Transfer) -> serde_json::Value {
    serde_json::json!({
        "transfer_id": t.transfer_id.to_string(),
        "item_id": t.item_id.to_string(),
        "from_warehouse_id": t.from_warehouse_id.to_string(),
        "to_warehouse_id": t.to_warehouse_id.to_string(),
        "qty_shipped": t.qty_shipped.normalize().to_string(),
        "qty_received": t.qty_received.normalize().to_string(),
        "qty_returned": t.qty_returned.normalize().to_string(),
        "qty_in_transit": t.qty_in_transit().normalize().to_string(),
        "value_shipped": crate::render::format_money(&t.value_shipped),
        "value_received": crate::render::format_money(&t.value_received),
        "unit_cost": format!("{:.8}", t.unit_cost),
        "state": t.state.as_str(),
        "dispatch_date": t.dispatch_date.to_db_string(),
    })
}

fn movement_result(outcome: &movements::MovementOutcome) -> serde_json::Value {
    let mut r = serde_json::json!({
        "movement": movement_json(&outcome.movement),
        "balance": balance_json(&outcome.balance),
        "journal_id": outcome.journal.as_ref().map(|(id, _)| id.to_string()),
        "journal_number": outcome.journal.as_ref().map(|(_, n)| n.clone()),
    });
    if outcome.journal.is_none() {
        r["journal_skipped"] = "zero_value".into();
    }
    if let Some(res) = &outcome.reservation {
        r["reservation"] = reservation_json(res);
    }
    r
}

fn movement_effects(
    outcome: &movements::MovementOutcome,
    book: Option<Uuid>,
) -> (Vec<BusinessId>, Vec<NewEffect>) {
    let mut bids = vec![bid(EFFECT_MOVEMENT, outcome.movement.movement_id)];
    let mut effects = vec![
        effect(
            EFFECT_MOVEMENT,
            "movement:0".into(),
            book,
            Some(outcome.movement.movement_id.to_string()),
        ),
        effect(
            EFFECT_BALANCE,
            "balance:0".into(),
            None,
            Some(format!(
                "{}:{}:{}",
                outcome.movement.item_id,
                outcome.movement.warehouse_id,
                outcome.movement.location_id
            )),
        ),
    ];
    if let Some((jid, _)) = &outcome.journal {
        bids.push(bid(EFFECT_JOURNAL, jid));
        effects.push(effect(
            EFFECT_JOURNAL,
            "journal:0".into(),
            book,
            Some(jid.to_string()),
        ));
    }
    if let Some(r) = &outcome.reservation {
        bids.push(bid(EFFECT_RESERVATION, r.reservation_id));
        effects.push(effect(
            EFFECT_RESERVATION,
            "reservation:0".into(),
            None,
            Some(r.reservation_id.to_string()),
        ));
    }
    (bids, effects)
}

// ===========================================================================
// Master data commands
// ===========================================================================

/// `inventory.item.create` — `entity:manage`.
pub async fn create_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ItemCreateSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_ITEM_CREATE,
        idempotency_key,
        serde_json::json!({
            "sku": spec.sku,
            "name": spec.name,
            "base_uom": spec.base_uom,
            "stock_policy": spec.stock_policy,
            "inventory_account_id": spec.inventory_account_id.to_string(),
            "cogs_account_id": spec.cogs_account_id.to_string(),
            "adjustment_account_id": spec.adjustment_account_id.to_string(),
            "uom_conversions": spec.uom_conversions.iter().map(|u| serde_json::json!({
                "uom": u.uom, "per_base": u.per_base.normalize().to_string(),
            })).collect::<Vec<_>>(),
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = master::create_item(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let item = &out.row;
            let bids = vec![bid(EFFECT_ITEM, item.item_id)];
            let effects = vec![effect(
                EFFECT_ITEM,
                "item:0".into(),
                None,
                Some(item.item_id.to_string()),
            )];
            Ok(uow::succeeded(
                serde_json::json!({
                    "item_id": item.item_id.to_string(),
                    "sku": item.sku,
                    "base_uom": item.base_uom,
                    "stock_policy": item.stock_policy.as_str(),
                    "created": out.created,
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.item.update` — `entity:manage`.
pub async fn update_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ItemUpdateSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_ITEM_UPDATE,
        idempotency_key,
        serde_json::json!({
            "item_id": spec.item_id.to_string(),
            "name": spec.name,
            "inventory_account_id": opt_u(spec.inventory_account_id),
            "cogs_account_id": opt_u(spec.cogs_account_id),
            "adjustment_account_id": opt_u(spec.adjustment_account_id),
            "active": spec.active,
        }),
        Some(CommandTarget {
            resource_kind: "item".to_string(),
            resource_id: spec.item_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let item = master::update_item(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![bid(EFFECT_ITEM, item.item_id)];
            let effects = vec![effect(
                EFFECT_ITEM,
                "item:0".into(),
                None,
                Some(item.item_id.to_string()),
            )];
            Ok(uow::succeeded(
                serde_json::json!({
                    "item_id": item.item_id.to_string(),
                    "lifecycle": item.lifecycle.as_str(),
                    "row_version": item.row_version,
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.warehouse.create` — `entity:manage`.
pub async fn create_warehouse(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: WarehouseCreateSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_WAREHOUSE_CREATE,
        idempotency_key,
        serde_json::json!({ "code": spec.code, "name": spec.name }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = master::create_warehouse(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let w = &out.row;
            let loc = rows::default_location(tx, &ctx_entity(&inv), &w.warehouse_id)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![bid(EFFECT_WAREHOUSE, w.warehouse_id)];
            let mut effects = vec![effect(
                EFFECT_WAREHOUSE,
                "warehouse:0".into(),
                None,
                Some(w.warehouse_id.to_string()),
            )];
            if let Some(l) = &loc {
                effects.push(effect(
                    EFFECT_LOCATION,
                    "location:0".into(),
                    None,
                    Some(l.location_id.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "warehouse_id": w.warehouse_id.to_string(),
                    "code": w.code,
                    "default_location_id": loc.as_ref().map(|l| l.location_id.to_string()),
                    "created": out.created,
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

fn ctx_entity(inv: &uow::Invocation) -> Uuid {
    inv.context.entity_id()
}

/// `inventory.location.create` — `entity:manage`.
pub async fn create_location(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: LocationCreateSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_LOCATION_CREATE,
        idempotency_key,
        serde_json::json!({
            "warehouse_id": spec.warehouse_id.to_string(),
            "code": spec.code,
            "is_default": spec.is_default,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = master::create_location(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![bid(EFFECT_LOCATION, out.row.location_id)];
            let effects = vec![effect(
                EFFECT_LOCATION,
                "location:0".into(),
                None,
                Some(out.row.location_id.to_string()),
            )];
            Ok(uow::succeeded(
                serde_json::json!({
                    "location_id": out.row.location_id.to_string(),
                    "warehouse_id": out.row.warehouse_id.to_string(),
                    "code": out.row.code,
                    "created": out.created,
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.warehouse.deactivate` — `entity:manage`. Terminal: there is
/// no reactivate command, and the warehouse guard permits only
/// `ACTIVE -> INACTIVE`.
pub async fn deactivate_warehouse(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: WarehouseDeactivateSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_WAREHOUSE_DEACTIVATE,
        idempotency_key,
        serde_json::json!({ "warehouse_id": spec.warehouse_id.to_string() }),
        Some(CommandTarget {
            resource_kind: "warehouse".to_string(),
            resource_id: spec.warehouse_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let w = master::deactivate_warehouse(tx, &inv.context, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![bid(EFFECT_WAREHOUSE, w.warehouse_id)];
            let effects = vec![effect(
                EFFECT_WAREHOUSE,
                "warehouse:0".into(),
                None,
                Some(w.warehouse_id.to_string()),
            )];
            Ok(uow::succeeded(
                serde_json::json!({
                    "warehouse_id": w.warehouse_id.to_string(),
                    "code": w.code,
                    "lifecycle": w.lifecycle.as_str(),
                    "row_version": w.row_version,
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.replenishment.set` — `entity:manage`. Sets or clears the reorder
/// rule of one item in one warehouse. The result carries the rule now in force
/// and the one it replaced, so the receipt records the old values.
pub async fn set_replenishment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReplenishmentSetSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let rule_json = spec.rule.as_ref().map(|r| {
        serde_json::json!({
            "reorder_point": r.reorder_point.normalize().to_string(),
            "reorder_qty": r.reorder_qty.normalize().to_string(),
            "lead_time_days": r.lead_time_days,
            "preferred_vendor_party_id": opt_u(r.preferred_vendor_party_id),
        })
    });
    let env = envelope(
        ctx,
        OP_REPLENISHMENT_SET,
        idempotency_key,
        serde_json::json!({
            "item_id": spec.item_id.to_string(),
            "warehouse_id": spec.warehouse_id.to_string(),
            "expected_version": spec.expected_version,
            "rule": rule_json,
        }),
        Some(CommandTarget {
            resource_kind: "replenishment_rule".to_string(),
            resource_id: format!("{}:{}", spec.item_id, spec.warehouse_id),
            expected_version: Some(spec.expected_version),
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = replenishment::set_replenishment(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let key = format!("{}:{}", out.item_id, out.warehouse_id);
            let bids = vec![bid(EFFECT_REPLENISHMENT, &key)];
            let effects = vec![effect(
                EFFECT_REPLENISHMENT,
                "replenishment:0".into(),
                None,
                Some(key),
            )];
            Ok(uow::succeeded(
                serde_json::json!({
                    "item_id": out.item_id.to_string(),
                    "warehouse_id": out.warehouse_id.to_string(),
                    "cleared": out.rule.is_none(),
                    "rule": out.rule.as_ref().map(replenishment::StoredRule::json),
                    "previous": out.previous.as_ref().map(replenishment::StoredRule::json),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.costing_policy.set` — `entity:manage`.
pub async fn set_costing_policy(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CostingPolicySetSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_POLICY_SET,
        idempotency_key,
        serde_json::json!({
            "book_id": spec.book_id.to_string(),
            "method": spec.method,
            "effective_from": spec.effective_from.to_db_string(),
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let p = master::set_costing_policy(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![bid(EFFECT_POLICY, p.policy_id)];
            let effects = vec![effect(
                EFFECT_POLICY,
                "policy:0".into(),
                Some(p.book_id),
                Some(p.policy_id.to_string()),
            )];
            Ok(uow::succeeded(
                serde_json::json!({
                    "policy_id": p.policy_id.to_string(),
                    "book_id": p.book_id.to_string(),
                    "method": p.method.as_str(),
                    "version": p.version,
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.source_document.register` — `entity:manage`.
pub async fn register_source_document(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SourceDocumentRegisterSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_SOURCE_DOC_REGISTER,
        idempotency_key,
        serde_json::json!({
            "kind": spec.kind.as_str(),
            "external_ref": spec.external_ref,
            "party_id": opt_u(spec.party_id),
            "header_id": opt_u(spec.header_id),
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "item_id": l.item_id.to_string(),
                "qty": l.qty.to_string(),
                "uom": l.uom,
                "unit_cost": l.unit_cost.map(|v| v.to_string()),
            })).collect::<Vec<_>>(),
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = master::register_source_document(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![bid(EFFECT_SOURCE_DOC, out.row.source_document_id)];
            let effects = vec![effect(
                EFFECT_SOURCE_DOC,
                "source-document:0".into(),
                None,
                Some(out.row.source_document_id.to_string()),
            )];
            Ok(uow::succeeded(
                serde_json::json!({
                    "source_document_id": out.row.source_document_id.to_string(),
                    "kind": out.row.kind.as_str(),
                    "created": out.created,
                    "lines": spec.lines.len(),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

// ===========================================================================
// Posting movement commands — `journal:post` + declared PostingScope so
// the UoW takes the period guards before the handler.
// ===========================================================================

/// `inventory.receipt` — `journal:post`.
pub async fn receipt(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReceiptSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::JOURNAL_POST)?;
    let env = envelope(
        ctx,
        OP_RECEIPT,
        idempotency_key,
        serde_json::json!({
            "item_id": spec.item_id.to_string(),
            "warehouse_id": spec.warehouse_id.to_string(),
            "location_id": opt_u(spec.location_id),
            "qty": spec.qty.to_string(),
            "uom": spec.uom,
            "unit_cost": spec.unit_cost.to_string(),
            "offset_account_number": spec.offset_account_number,
            "accounting_date": spec.accounting_date.to_db_string(),
            "book_id": spec.book_id.to_string(),
            "source_document_id": opt_u(spec.source_document_id),
            "source_line_id": opt_u(spec.source_line_id),
            "is_return": spec.is_return,
        }),
        Some(CommandTarget {
            resource_kind: "stock_balance".to_string(),
            resource_id: format!("{}:{}", spec.item_id, spec.warehouse_id),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            // Aggregate tier before the stock tier — the bridge takes
            // the same profile lock before the account tier.
            stock::lock_profile_for_posting(tx, &ctx_entity(&inv))
                .await
                .map_err(InventoryError::into_command)?;
            let outcome = movements::receipt(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let (bids, effects) = movement_effects(&outcome, Some(spec.book_id));
            Ok(uow::succeeded(movement_result(&outcome), bids, effects))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.issue` — `journal:post`.
pub async fn issue(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: IssueSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::JOURNAL_POST)?;
    let env = envelope(
        ctx,
        OP_ISSUE,
        idempotency_key,
        serde_json::json!({
            "item_id": spec.item_id.to_string(),
            "warehouse_id": spec.warehouse_id.to_string(),
            "location_id": opt_u(spec.location_id),
            "qty": spec.qty.to_string(),
            "uom": spec.uom,
            "reservation_id": opt_u(spec.reservation_id),
            "accounting_date": spec.accounting_date.to_db_string(),
            "book_id": spec.book_id.to_string(),
            "source_document_id": opt_u(spec.source_document_id),
            "source_line_id": opt_u(spec.source_line_id),
            "is_return": spec.is_return,
            "offset_account_number": spec.offset_account_number,
        }),
        Some(CommandTarget {
            resource_kind: "stock_balance".to_string(),
            resource_id: format!("{}:{}", spec.item_id, spec.warehouse_id),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            stock::lock_profile_for_posting(tx, &ctx_entity(&inv))
                .await
                .map_err(InventoryError::into_command)?;
            let outcome = movements::issue(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let (bids, effects) = movement_effects(&outcome, Some(spec.book_id));
            Ok(uow::succeeded(movement_result(&outcome), bids, effects))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.adjust` — `journal:post`.
pub async fn adjust(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AdjustmentSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::JOURNAL_POST)?;
    let mut payload = serde_json::json!({
        "item_id": spec.item_id.to_string(),
        "warehouse_id": spec.warehouse_id.to_string(),
        "location_id": opt_u(spec.location_id),
        "kind": spec.kind.as_str(),
        "qty_delta": spec.qty_delta.map(|d| d.to_string()),
        "value_delta": spec.value_delta.map(|d| d.to_string()),
        "offset_account_number": spec.offset_account_number,
        "accounting_date": spec.accounting_date.to_db_string(),
        "book_id": spec.book_id.to_string(),
        "source_document_id": opt_u(spec.source_document_id),
        "source_movement_id": opt_u(spec.source_movement_id),
    });
    // Only a count carries the version it saw. The key is left out when
    // absent so an adjustment recorded before it existed still replays under
    // the same request digest.
    if let Some(map) = payload.as_object_mut() {
        if let Some(version) = spec.expected_balance_version {
            map.insert("expected_balance_version".to_string(), version.into());
        }
        if let Some(reason) = &spec.reason {
            map.insert("reason".to_string(), reason.clone().into());
        }
    }
    let env = envelope(
        ctx,
        OP_ADJUST,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "stock_balance".to_string(),
            resource_id: format!("{}:{}", spec.item_id, spec.warehouse_id),
            expected_version: None,
        }),
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            stock::lock_profile_for_posting(tx, &ctx_entity(&inv))
                .await
                .map_err(InventoryError::into_command)?;
            let outcome = movements::adjust(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let (bids, effects) = movement_effects(&outcome, Some(spec.book_id));
            Ok(uow::succeeded(movement_result(&outcome), bids, effects))
        })
    })
    .await
    .map_err(InventoryError::from)
}

// ===========================================================================
// Stock-only commands — `journal:adjust` (no posting scope: no journal
// is written, so no period guard is taken).
// ===========================================================================

/// `inventory.reserve` — `journal:adjust`.
pub async fn reserve(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReserveSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_RESERVE,
        idempotency_key,
        serde_json::json!({
            "item_id": spec.item_id.to_string(),
            "warehouse_id": spec.warehouse_id.to_string(),
            "location_id": opt_u(spec.location_id),
            "qty": spec.qty.to_string(),
            "uom": spec.uom,
            "source_document_id": opt_u(spec.source_document_id),
            "expires_on": spec.expires_on.map(|d| d.to_db_string()),
        }),
        Some(CommandTarget {
            resource_kind: "stock_balance".to_string(),
            resource_id: format!("{}:{}", spec.item_id, spec.warehouse_id),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = reservations::reserve(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![bid(EFFECT_RESERVATION, outcome.reservation.reservation_id)];
            let effects = vec![
                effect(
                    EFFECT_RESERVATION,
                    "reservation:0".into(),
                    None,
                    Some(outcome.reservation.reservation_id.to_string()),
                ),
                effect(
                    EFFECT_BALANCE,
                    "balance:0".into(),
                    None,
                    Some(format!(
                        "{}:{}:{}",
                        outcome.balance.item_id,
                        outcome.balance.warehouse_id,
                        outcome.balance.location_id
                    )),
                ),
            ];
            Ok(uow::succeeded(
                serde_json::json!({
                    "reservation": reservation_json(&outcome.reservation),
                    "balance": balance_json(&outcome.balance),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.reservation.release` — `journal:adjust`.
pub async fn release_reservation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReleaseReservationSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_RELEASE,
        idempotency_key,
        serde_json::json!({
            "reservation_id": spec.reservation_id.to_string(),
            "qty": spec.qty.map(|q| q.to_string()),
        }),
        Some(CommandTarget {
            resource_kind: "reservation".to_string(),
            resource_id: spec.reservation_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = reservations::release(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![bid(EFFECT_RESERVATION, outcome.reservation.reservation_id)];
            let effects = vec![effect(
                EFFECT_RESERVATION,
                "reservation:0".into(),
                None,
                Some(outcome.reservation.reservation_id.to_string()),
            )];
            Ok(uow::succeeded(
                serde_json::json!({
                    "reservation": reservation_json(&outcome.reservation),
                    "balance": balance_json(&outcome.balance),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.transfer.dispatch` — `journal:adjust`.
pub async fn transfer_dispatch(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TransferDispatchSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_TRANSFER_DISPATCH,
        idempotency_key,
        serde_json::json!({
            "item_id": spec.item_id.to_string(),
            "from_warehouse_id": spec.from_warehouse_id.to_string(),
            "from_location_id": opt_u(spec.from_location_id),
            "to_warehouse_id": spec.to_warehouse_id.to_string(),
            "to_location_id": opt_u(spec.to_location_id),
            "qty": spec.qty.to_string(),
            "uom": spec.uom,
            "book_id": spec.book_id.to_string(),
            "dispatch_date": spec.dispatch_date.to_db_string(),
            "source_document_id": opt_u(spec.source_document_id),
        }),
        Some(CommandTarget {
            resource_kind: "stock_balance".to_string(),
            resource_id: format!("{}:{}", spec.item_id, spec.from_warehouse_id),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = transfers::dispatch(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![
                bid(EFFECT_TRANSFER, outcome.transfer.transfer_id),
                bid(EFFECT_MOVEMENT, outcome.movement.movement_id),
            ];
            let effects = vec![
                effect(
                    EFFECT_TRANSFER,
                    "transfer:0".into(),
                    None,
                    Some(outcome.transfer.transfer_id.to_string()),
                ),
                effect(
                    EFFECT_MOVEMENT,
                    "movement:0".into(),
                    None,
                    Some(outcome.movement.movement_id.to_string()),
                ),
            ];
            Ok(uow::succeeded(
                serde_json::json!({
                    "transfer": transfer_json(&outcome.transfer),
                    "movement": movement_json(&outcome.movement),
                    "balance": balance_json(&outcome.balance),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.transfer.receive` — `journal:adjust`.
pub async fn transfer_receive(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TransferReceiveSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_TRANSFER_RECEIVE,
        idempotency_key,
        serde_json::json!({
            "transfer_id": spec.transfer_id.to_string(),
            "qty": spec.qty.map(|q| q.to_string()),
            "receive_date": spec.receive_date.to_db_string(),
        }),
        Some(CommandTarget {
            resource_kind: "transfer".to_string(),
            resource_id: spec.transfer_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = transfers::receive(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![
                bid(EFFECT_TRANSFER, outcome.transfer.transfer_id),
                bid(EFFECT_MOVEMENT, outcome.movement.movement_id),
            ];
            let effects = vec![
                effect(
                    EFFECT_TRANSFER,
                    "transfer:0".into(),
                    None,
                    Some(outcome.transfer.transfer_id.to_string()),
                ),
                effect(
                    EFFECT_MOVEMENT,
                    "movement:0".into(),
                    None,
                    Some(outcome.movement.movement_id.to_string()),
                ),
            ];
            Ok(uow::succeeded(
                serde_json::json!({
                    "transfer": transfer_json(&outcome.transfer),
                    "movement": movement_json(&outcome.movement),
                    "balance": balance_json(&outcome.balance),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

/// `inventory.transfer.cancel` — `journal:adjust`.
pub async fn transfer_cancel(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TransferCancelSpec,
) -> Result<Execution, InventoryError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_TRANSFER_CANCEL,
        idempotency_key,
        serde_json::json!({
            "transfer_id": spec.transfer_id.to_string(),
            "cancel_date": spec.cancel_date.to_db_string(),
        }),
        Some(CommandTarget {
            resource_kind: "transfer".to_string(),
            resource_id: spec.transfer_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = transfers::cancel(tx, &inv.context, &inv, &spec)
                .await
                .map_err(InventoryError::into_command)?;
            let bids = vec![
                bid(EFFECT_TRANSFER, outcome.transfer.transfer_id),
                bid(EFFECT_MOVEMENT, outcome.movement.movement_id),
            ];
            let effects = vec![
                effect(
                    EFFECT_TRANSFER,
                    "transfer:0".into(),
                    None,
                    Some(outcome.transfer.transfer_id.to_string()),
                ),
                effect(
                    EFFECT_MOVEMENT,
                    "movement:0".into(),
                    None,
                    Some(outcome.movement.movement_id.to_string()),
                ),
            ];
            Ok(uow::succeeded(
                serde_json::json!({
                    "transfer": transfer_json(&outcome.transfer),
                    "movement": movement_json(&outcome.movement),
                    "balance": balance_json(&outcome.balance),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(InventoryError::from)
}

// ===========================================================================
// Reads — plain tenant-scoped queries (no receipts)
// ===========================================================================

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, InventoryError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, InventoryError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            f(tx).await
        })
    })
    .await
}

/// Read one item — `party:read`.
pub async fn get_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    item_id: Uuid,
) -> Result<Option<Item>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { rows::get_item(tx, &entity_id, &item_id).await })
    })
    .await
}

/// Read one stock balance resource — `party:read`. `None` when no
/// movement has touched the resource yet.
pub async fn get_balance(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    item_id: Uuid,
    warehouse_id: Uuid,
    location_id: Uuid,
) -> Result<Option<StockBalance>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            rows::get_balance(tx, &entity_id, &item_id, &warehouse_id, &location_id).await
        })
    })
    .await
}

/// List balances for the entity, optionally narrowed — `party:read`.
pub async fn list_balances(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    item_id: Option<Uuid>,
    warehouse_id: Option<Uuid>,
    limit: i64,
) -> Result<Vec<StockBalance>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            rows::list_balances(
                tx,
                &entity_id,
                item_id.as_ref(),
                warehouse_id.as_ref(),
                limit,
            )
            .await
        })
    })
    .await
}

/// Read one movement — `party:read`.
pub async fn get_movement(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    movement_id: Uuid,
) -> Result<Option<StockMovement>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { rows::get_movement(tx, &entity_id, &movement_id).await })
    })
    .await
}

/// The item's movement spine (commit order), optionally narrowed to one
/// warehouse — `party:read`.
pub async fn list_movements(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    item_id: Uuid,
    warehouse_id: Option<Uuid>,
    limit: i64,
) -> Result<Vec<StockMovement>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            rows::list_movements(tx, &entity_id, &item_id, warehouse_id.as_ref(), limit).await
        })
    })
    .await
}

/// Read one reservation — `party:read`.
pub async fn get_reservation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    reservation_id: Uuid,
) -> Result<Option<Reservation>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { rows::get_reservation(tx, &entity_id, &reservation_id).await })
    })
    .await
}

/// List reservations, optionally narrowed — `party:read`.
pub async fn list_reservations(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    item_id: Option<Uuid>,
    warehouse_id: Option<Uuid>,
    state: Option<ReservationState>,
    limit: i64,
) -> Result<Vec<Reservation>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            rows::list_reservations(
                tx,
                &entity_id,
                item_id.as_ref(),
                warehouse_id.as_ref(),
                state,
                limit,
            )
            .await
        })
    })
    .await
}

/// Read one transfer — `party:read`.
pub async fn get_transfer(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    transfer_id: Uuid,
) -> Result<Option<Transfer>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { rows::get_transfer(tx, &entity_id, &transfer_id).await })
    })
    .await
}

/// List transfers, optionally narrowed — `party:read`.
pub async fn list_transfers(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    item_id: Option<Uuid>,
    state: Option<TransferState>,
    limit: i64,
) -> Result<Vec<Transfer>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            rows::list_transfers(tx, &entity_id, item_id.as_ref(), state, limit).await
        })
    })
    .await
}

/// The active costing policy for (entity, book) — `party:read`.
pub async fn get_costing_policy(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    book_id: Uuid,
) -> Result<Option<CostingPolicy>, InventoryError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { rows::active_costing_policy(tx, &entity_id, &book_id).await })
    })
    .await
}
