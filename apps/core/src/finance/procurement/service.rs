//! The command surface of `finance::procurement` — every write is a
//! typed command through `uow::execute` (receipt + effects + audit in
//! the same tx). No command in this lane declares a `posting` scope except
//! `receipt.receive`: commitment, receipt, and billing state changes produce
//! zero ledger/journal effect by construction — money facts enter the books
//! when C04 posts a bill (O04's matching adapters call the
//! `mark_billed`/`mark_paid` hooks here), or when goods are put into stock or
//! returned (DR inventory / CR GRNI, and its reversal).
//!
//! Capability mapping (the fixed §8.1 vocabulary — contract-impact
//! records the proposed `procurement:*` split):
//! - requisition/po create·submit·cancel·retry_reserve·retry_commit·
//!   convert, receipt.record → `bill:draft`
//! - receipt.receive → `bill:draft` and `journal:post` (it records the
//!   receipt and posts the stock and accrual journals)
//! - requisition/po decide, receipt.decide_tolerance → `bill:approve`
//!   (approver spec carries `requester_neq_approver` SoD)
//! - po.mark_billed → `bill:post`
//! - po.mark_paid → `payment:record`
//! - budget.create / budget.close → `policy:manage`
//! - reads → `party:read`

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    open_routing_target, roles::capability, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::{CommandEnvelope, PostingScope};
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::billing;
use super::budget;
use super::error::ProcurementError;
use super::orders;
use super::receipts;
use super::receiving;
use super::requisitions;
use super::rows;
use super::types::*;

/// Command-type vocabulary (the `command_type` on receipts).
pub const OP_BUDGET_CREATE: &str = "procurement.budget.create";
pub const OP_BUDGET_CLOSE: &str = "procurement.budget.close";
pub const OP_REQ_CREATE: &str = "procurement.requisition.create";
pub const OP_REQ_SUBMIT: &str = "procurement.requisition.submit";
pub const OP_REQ_DECIDE: &str = requisitions::OP_REQ_DECIDE;
pub const OP_REQ_CANCEL: &str = "procurement.requisition.cancel";
pub const OP_REQ_RETRY: &str = "procurement.requisition.retry_reserve";
pub const OP_REQ_CONVERT: &str = "procurement.requisition.convert";
pub const OP_PO_CREATE: &str = "procurement.po.create";
pub const OP_PO_SUBMIT: &str = "procurement.po.submit";
pub const OP_PO_DECIDE: &str = orders::OP_PO_DECIDE;
pub const OP_PO_CANCEL: &str = "procurement.po.cancel";
pub const OP_PO_RETRY: &str = "procurement.po.retry_commit";
pub const OP_RECEIPT_RECORD: &str = "procurement.receipt.record";
pub const OP_RECEIPT_DECIDE: &str = "procurement.receipt.decide_tolerance";
pub const OP_RECEIPT_RECEIVE: &str = "procurement.receipt.receive";
pub const OP_PO_MARK_BILLED: &str = "procurement.po.mark_billed";
pub const OP_PO_MARK_PAID: &str = "procurement.po.mark_paid";

const EFFECT_BUDGET: &str = "PROC_BUDGET";
#[allow(dead_code)]
const EFFECT_BUDGET_EVENT: &str = "PROC_BUDGET_EVENT";
const EFFECT_REQUISITION: &str = "PROC_REQUISITION";
const EFFECT_PO: &str = "PROC_PO";
const EFFECT_RECEIPT: &str = "PROC_RECEIPT";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
const EFFECT_APPROVAL: &str = "APPROVAL";
const EFFECT_MOVEMENT: &str = "INV_MOVEMENT";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ProcurementError> {
    if !ctx.has_capability(cap) {
        return Err(ProcurementError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        // Commitment lane — nothing here posts to the ledger.
        posting: None,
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

fn money(d: &Decimal) -> serde_json::Value {
    crate::render::format_money(d).into()
}

fn opt_u(v: Option<Uuid>) -> serde_json::Value {
    v.map(|u| u.to_string().into())
        .unwrap_or(serde_json::Value::Null)
}

fn opt_s(v: &Option<String>) -> serde_json::Value {
    v.clone()
        .map(serde_json::Value::String)
        .unwrap_or(serde_json::Value::Null)
}

// ---------------------------------------------------------------------------
// JSON views
// ---------------------------------------------------------------------------

fn budget_json(b: &Budget) -> serde_json::Value {
    serde_json::json!({
        "budget_id": b.budget_id.to_string(),
        "entity_id": b.entity_id.to_string(),
        "book_id": opt_u(b.book_id),
        "name": b.name,
        "currency": b.currency,
        "enforcement": b.enforcement.as_str(),
        "period_start": b.period_start.to_db_string(),
        "period_end": b.period_end.to_db_string(),
        "limit_amount": money(&b.limit_amount),
        "reserved": money(&b.reserved),
        "committed": money(&b.committed),
        "accrued": money(&b.accrued),
        "invoiced": money(&b.invoiced),
        "paid": money(&b.paid),
        "released": money(&b.released),
        "remaining": money(&b.remaining()),
        "forecast": money(&b.forecast()),
        "consumed": money(&b.consumed()),
        "lifecycle": b.lifecycle.as_str(),
        "row_version": b.row_version,
    })
}

fn requisition_json(r: &Requisition) -> serde_json::Value {
    serde_json::json!({
        "requisition_id": r.requisition_id.to_string(),
        "entity_id": r.entity_id.to_string(),
        "book_id": opt_u(r.book_id),
        "budget_id": opt_u(r.budget_id),
        "party_id": opt_u(r.party_id),
        "requester_id": r.requester_id.to_string(),
        "currency": r.currency,
        "estimated_total": money(&r.estimated_total),
        "reserved_amount": money(&r.reserved_amount),
        "needed_by": r.needed_by.map(|d| d.to_db_string()),
        "lifecycle": r.lifecycle.as_str(),
        "approval_id": opt_u(r.approval_id),
        "converted_po_id": opt_u(r.converted_po_id),
        "row_version": r.row_version,
    })
}

fn requisition_line_json(l: &RequisitionLine) -> serde_json::Value {
    serde_json::json!({
        "requisition_line_id": l.requisition_line_id.to_string(),
        "seq": l.seq,
        "line_kind": l.line_kind.as_str(),
        "description": l.description,
        "quantity": l.quantity.to_string(),
        "estimated_unit_price": l.estimated_unit_price.to_string(),
    })
}

fn po_json(p: &PurchaseOrder) -> serde_json::Value {
    serde_json::json!({
        "po_id": p.po_id.to_string(),
        "entity_id": p.entity_id.to_string(),
        "book_id": opt_u(p.book_id),
        "requisition_id": opt_u(p.requisition_id),
        "party_id": p.party_id.to_string(),
        "budget_id": opt_u(p.budget_id),
        "po_ref": opt_s(&p.po_ref),
        "currency": p.currency,
        "committed_total": money(&p.committed_total),
        "committed_amount": money(&p.committed_amount),
        "lifecycle": p.lifecycle.as_str(),
        "billing_state": p.billing_state.as_str(),
        "approval_id": opt_u(p.approval_id),
        "closed_at": p.closed_at.map(|t| t.to_rfc3339()),
        "row_version": p.row_version,
    })
}

fn po_line_json(l: &PoLine) -> serde_json::Value {
    serde_json::json!({
        "po_line_id": l.po_line_id.to_string(),
        "seq": l.seq,
        "line_kind": l.line_kind.as_str(),
        "requisition_line_id": opt_u(l.requisition_line_id),
        "description": l.description,
        "ordered_qty": l.ordered_qty.to_string(),
        "unit_price": l.unit_price.to_string(),
        "extended_amount": money(&l.extended_amount),
        "received_qty": l.received_qty.to_string(),
        "returned_qty": l.returned_qty.to_string(),
        "net_received": l.net_received().to_string(),
        "outstanding": l.outstanding().to_string(),
        "billed_qty": l.billed_qty.to_string(),
        "billed_value": money(&l.billed_value),
        "paid_value": money(&l.paid_value),
        "cancelled_qty": l.cancelled_qty.to_string(),
        "over_tolerance_pct": l.over_tolerance_pct.to_string(),
        "receivable_ceiling": l.receivable_ceiling.to_string(),
        "breach_state": l.breach_state.as_str(),
    })
}

fn receipt_json(r: &Receipt) -> serde_json::Value {
    serde_json::json!({
        "receipt_id": r.receipt_id.to_string(),
        "entity_id": r.entity_id.to_string(),
        "po_id": r.po_id.to_string(),
        "doc_kind": r.doc_kind.as_str(),
        "receipt_ref": r.receipt_ref,
        "doc_date": r.doc_date.to_db_string(),
        "recorded_by_id": r.recorded_by_id.to_string(),
        "lifecycle": r.lifecycle.as_str(),
        "tolerance_work_item_id": opt_u(r.tolerance_work_item_id),
        "decided_by_id": opt_u(r.decided_by_id),
        "row_version": r.row_version,
    })
}

fn receipt_line_json(l: &ReceiptLine) -> serde_json::Value {
    serde_json::json!({
        "receipt_line_id": l.receipt_line_id.to_string(),
        "po_line_id": l.po_line_id.to_string(),
        "kind": l.kind.as_str(),
        "quantity": l.quantity.to_string(),
        "unit_price": l.unit_price.to_string(),
        "value_amount": money(&l.value_amount),
    })
}

// ---------------------------------------------------------------------------
// budget admin
// ---------------------------------------------------------------------------

/// `procurement.budget.create` — open an ACTIVE budget (the single
/// spend authority). `policy:manage`.
pub async fn create_budget(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: BudgetCreateSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_BUDGET_CREATE,
        idempotency_key,
        serde_json::json!({
            "name": spec.name,
            "book_id": opt_u(spec.book_id),
            "currency": spec.currency,
            "enforcement": spec.enforcement,
            "period_start": spec.period_start.to_db_string(),
            "period_end": spec.period_end.to_db_string(),
            "limit_amount": crate::render::format_money(&spec.limit_amount),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let b = budget::create(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "budget": budget_json(&b) }),
                vec![bid("PROC_BUDGET", b.budget_id)],
                vec![effect(
                    EFFECT_BUDGET,
                    "budget:0".into(),
                    b.book_id,
                    Some(b.budget_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.budget.close` — freeze the budget (RELEASEs still
/// drain open holds). `policy:manage`.
pub async fn close_budget(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: BudgetCloseSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_BUDGET_CLOSE,
        idempotency_key,
        serde_json::json!({ "budget_id": spec.budget_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let b = budget::close(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "budget": budget_json(&b) }),
                vec![bid("PROC_BUDGET", b.budget_id)],
                vec![effect(
                    EFFECT_BUDGET,
                    "budget:0".into(),
                    b.book_id,
                    Some(b.budget_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

// ---------------------------------------------------------------------------
// requisition lifecycle
// ---------------------------------------------------------------------------

/// `procurement.requisition.create` — a DRAFT spend intent. `bill:draft`.
pub async fn create_requisition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RequisitionCreateSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_REQ_CREATE,
        idempotency_key,
        serde_json::json!({
            "book_id": opt_u(spec.book_id),
            "budget_id": opt_u(spec.budget_id),
            "party_id": opt_u(spec.party_id),
            "currency": spec.currency,
            "needed_by": spec.needed_by.map(|d| d.to_db_string()),
            "justification": spec.justification,
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "line_kind": l.line_kind,
                "description": l.description,
                "quantity": l.quantity.to_string(),
                "estimated_unit_price": l.estimated_unit_price.to_string(),
            })).collect::<Vec<_>>(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = requisitions::create(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "requisition": requisition_json(&out.requisition),
                    "lines": out.lines.iter().map(requisition_line_json).collect::<Vec<_>>(),
                    "deduplicated": out.deduplicated,
                }),
                vec![bid("PROC_REQUISITION", out.requisition.requisition_id)],
                vec![effect(
                    EFFECT_REQUISITION,
                    "requisition:0".into(),
                    out.requisition.book_id,
                    Some(out.requisition.requisition_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.requisition.submit` — bind the approve intent into a
/// P10 approval (`bill:approve`, SoD). `bill:draft`.
pub async fn submit_requisition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RequisitionSubmitSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_REQ_SUBMIT,
        idempotency_key,
        serde_json::json!({ "requisition_id": spec.requisition_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = requisitions::submit(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            let mut bids = vec![
                bid("PROC_REQUISITION", out.requisition.requisition_id),
                bid("APPROVAL", out.approval_id),
            ];
            let mut effects = vec![
                effect(
                    EFFECT_REQUISITION,
                    "requisition:0".into(),
                    out.requisition.book_id,
                    Some(out.requisition.requisition_id.to_string()),
                ),
                effect(
                    EFFECT_APPROVAL,
                    "approval:0".into(),
                    out.requisition.book_id,
                    Some(out.approval_id.to_string()),
                ),
            ];
            if let Some(wi) = out.work_item_id {
                bids.push(bid("WORK_ITEM", wi));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    None,
                    Some(wi.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "requisition": requisition_json(&out.requisition),
                    "approval_id": out.approval_id.to_string(),
                    "deduplicated": out.deduplicated,
                    "work_item_id": opt_u(out.work_item_id),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.requisition.decide` — the approver's decision; APPROVE
/// attempts the hard-limit reservation in the same tx (a shortfall
/// parks the requisition + WorkItem and records a DENIED outcome).
/// `bill:approve`.
pub async fn decide_requisition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RequisitionDecideSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_REQ_DECIDE,
        idempotency_key,
        serde_json::json!({
            "requisition_id": spec.requisition_id.to_string(),
            "decision": spec.decision,
            "reason": spec.reason,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = requisitions::decide(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            match out {
                requisitions::ReqDecideOutcome::Applied {
                    requisition,
                    approval_state,
                    budget_denied,
                } => {
                    let mut bids = vec![bid("PROC_REQUISITION", requisition.requisition_id)];
                    let mut effects = vec![effect(
                        EFFECT_REQUISITION,
                        "requisition:0".into(),
                        requisition.book_id,
                        Some(requisition.requisition_id.to_string()),
                    )];
                    if let Some((_reason, wi)) = &budget_denied {
                        bids.push(bid("WORK_ITEM", *wi));
                        effects.push(effect(
                            EFFECT_WORK_ITEM,
                            "work-item:0".into(),
                            None,
                            Some(wi.to_string()),
                        ));
                    }
                    if let Some((reason, wi)) = budget_denied {
                        // The approval landed but the reservation didn't —
                        // a recorded denial with the parked WorkItem.
                        return Ok(uow::recorded(
                            OutcomeKind::Denied,
                            "INSUFFICIENT_RESIDUAL",
                            &reason,
                            serde_json::json!({
                                "requisition": requisition_json(&requisition),
                                "approval_state": approval_state.as_str(),
                                "budget_shortfall": true,
                                "work_item_id": wi.to_string(),
                            }),
                        ));
                    }
                    Ok(uow::succeeded(
                        serde_json::json!({
                            "requisition": requisition_json(&requisition),
                            "approval_state": approval_state.as_str(),
                        }),
                        bids,
                        effects,
                    ))
                }
                requisitions::ReqDecideOutcome::Expired => Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "APPROVAL_STALE",
                    "approval_expired",
                    serde_json::json!({ "requisition_id": spec.requisition_id.to_string() }),
                )),
            }
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.requisition.retry_reserve` — re-attempt a parked
/// reservation under the still-APPROVED approval. `bill:draft`.
pub async fn retry_reserve_requisition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RequisitionRetrySpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_REQ_RETRY,
        idempotency_key,
        serde_json::json!({ "requisition_id": spec.requisition_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = requisitions::retry_reserve(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            match out {
                requisitions::ReqDecideOutcome::Applied {
                    requisition,
                    approval_state,
                    budget_denied,
                } => {
                    let mut bids = vec![bid("PROC_REQUISITION", requisition.requisition_id)];
                    let mut effects = vec![effect(
                        EFFECT_REQUISITION,
                        "requisition:0".into(),
                        requisition.book_id,
                        Some(requisition.requisition_id.to_string()),
                    )];
                    if let Some((_r, wi)) = &budget_denied {
                        bids.push(bid("WORK_ITEM", *wi));
                        effects.push(effect(
                            EFFECT_WORK_ITEM,
                            "work-item:0".into(),
                            None,
                            Some(wi.to_string()),
                        ));
                    }
                    if let Some((reason, wi)) = budget_denied {
                        return Ok(uow::recorded(
                            OutcomeKind::Denied,
                            "INSUFFICIENT_RESIDUAL",
                            &reason,
                            serde_json::json!({
                                "requisition": requisition_json(&requisition),
                                "approval_state": approval_state.as_str(),
                                "budget_shortfall": true,
                                "work_item_id": wi.to_string(),
                            }),
                        ));
                    }
                    Ok(uow::succeeded(
                        serde_json::json!({
                            "requisition": requisition_json(&requisition),
                            "approval_state": approval_state.as_str(),
                        }),
                        bids,
                        effects,
                    ))
                }
                requisitions::ReqDecideOutcome::Expired => Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "APPROVAL_STALE",
                    "approval_expired",
                    serde_json::json!({ "requisition_id": spec.requisition_id.to_string() }),
                )),
            }
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.requisition.cancel` — release any held reservation;
/// terminal CANCELLED. `bill:draft`.
pub async fn cancel_requisition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RequisitionCancelSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_REQ_CANCEL,
        idempotency_key,
        serde_json::json!({
            "requisition_id": spec.requisition_id.to_string(),
            "reason": spec.reason,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = requisitions::cancel(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "requisition": requisition_json(&out.requisition),
                    "released_amount": money(&out.released_amount),
                    "release_deduplicated": out.release_deduplicated,
                }),
                vec![bid("PROC_REQUISITION", out.requisition.requisition_id)],
                vec![effect(
                    EFFECT_REQUISITION,
                    "requisition:0".into(),
                    out.requisition.book_id,
                    Some(out.requisition.requisition_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.requisition.convert` — carry an APPROVED requisition
/// into a DRAFT purchase order (the reservation hands off at the PO's
/// own approval). `bill:draft`.
pub async fn convert_requisition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RequisitionConvertSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_REQ_CONVERT,
        idempotency_key,
        serde_json::json!({
            "requisition_id": spec.requisition_id.to_string(),
            "party_id": spec.party_id.to_string(),
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "requisition_line_id": opt_u(l.requisition_line_id),
                "line_kind": l.line_kind,
                "description": l.description,
                "ordered_qty": l.ordered_qty.to_string(),
                "unit_price": l.unit_price.to_string(),
                "over_tolerance_pct": l.over_tolerance_pct.to_string(),
            })).collect::<Vec<_>>(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = requisitions::convert(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "requisition": requisition_json(&out.requisition),
                    "po": po_json(&out.po),
                    "po_lines": out.po_lines.iter().map(po_line_json).collect::<Vec<_>>(),
                    "deduplicated": out.deduplicated,
                }),
                vec![
                    bid("PROC_REQUISITION", out.requisition.requisition_id),
                    bid("PROC_PO", out.po.po_id),
                ],
                vec![
                    effect(
                        EFFECT_REQUISITION,
                        "requisition:0".into(),
                        out.requisition.book_id,
                        Some(out.requisition.requisition_id.to_string()),
                    ),
                    effect(
                        EFFECT_PO,
                        "po:0".into(),
                        out.po.book_id,
                        Some(out.po.po_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

// ---------------------------------------------------------------------------
// purchase order lifecycle
// ---------------------------------------------------------------------------

/// `procurement.po.create` — a standalone DRAFT PO. `bill:draft`.
pub async fn create_po(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PoCreateSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_PO_CREATE,
        idempotency_key,
        serde_json::json!({
            "book_id": opt_u(spec.book_id),
            "party_id": spec.party_id.to_string(),
            "budget_id": opt_u(spec.budget_id),
            "currency": spec.currency,
            "po_ref": spec.po_ref,
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "line_kind": l.line_kind,
                "description": l.description,
                "ordered_qty": l.ordered_qty.to_string(),
                "unit_price": l.unit_price.to_string(),
                "over_tolerance_pct": l.over_tolerance_pct.to_string(),
            })).collect::<Vec<_>>(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::create(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "po": po_json(&out.po),
                    "po_lines": out.lines.iter().map(po_line_json).collect::<Vec<_>>(),
                    "deduplicated": out.deduplicated,
                }),
                vec![bid("PROC_PO", out.po.po_id)],
                vec![effect(
                    EFFECT_PO,
                    "po:0".into(),
                    out.po.book_id,
                    Some(out.po.po_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.po.submit` — bind the approve intent (`bill:approve`,
/// SoD) into a P10 approval. `bill:draft`.
pub async fn submit_po(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PoSubmitSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_PO_SUBMIT,
        idempotency_key,
        serde_json::json!({ "po_id": spec.po_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::submit(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            let mut bids = vec![
                bid("PROC_PO", out.po.po_id),
                bid("APPROVAL", out.approval_id),
            ];
            let mut effects = vec![
                effect(
                    EFFECT_PO,
                    "po:0".into(),
                    out.po.book_id,
                    Some(out.po.po_id.to_string()),
                ),
                effect(
                    EFFECT_APPROVAL,
                    "approval:0".into(),
                    out.po.book_id,
                    Some(out.approval_id.to_string()),
                ),
            ];
            if let Some(wi) = out.work_item_id {
                bids.push(bid("WORK_ITEM", wi));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    None,
                    Some(wi.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "po": po_json(&out.po),
                    "approval_id": out.approval_id.to_string(),
                    "deduplicated": out.deduplicated,
                    "work_item_id": opt_u(out.work_item_id),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

fn po_decide_envelope(
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: &PoDecideSpec,
) -> CommandEnvelope {
    envelope(
        ctx,
        OP_PO_DECIDE,
        idempotency_key,
        serde_json::json!({
            "po_id": spec.po_id.to_string(),
            "decision": spec.decision,
            "reason": spec.reason,
        }),
    )
}

fn po_decide_result(
    out: orders::PoDecideOutcome,
    spec_po_id: Uuid,
) -> Result<HandlerOutcome, ProcurementError> {
    match out {
        orders::PoDecideOutcome::Applied {
            po,
            approval_state,
            budget_denied,
        } => {
            let mut bids = vec![bid("PROC_PO", po.po_id)];
            let mut effects = vec![effect(
                EFFECT_PO,
                "po:0".into(),
                po.book_id,
                Some(po.po_id.to_string()),
            )];
            if let Some((_r, wi)) = &budget_denied {
                bids.push(bid("WORK_ITEM", *wi));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    None,
                    Some(wi.to_string()),
                ));
            }
            if let Some((reason, wi)) = budget_denied {
                return Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "INSUFFICIENT_RESIDUAL",
                    &reason,
                    serde_json::json!({
                        "po": po_json(&po),
                        "approval_state": approval_state.as_str(),
                        "budget_shortfall": true,
                        "work_item_id": wi.to_string(),
                    }),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "po": po_json(&po),
                    "approval_state": approval_state.as_str(),
                }),
                bids,
                effects,
            ))
        }
        orders::PoDecideOutcome::Expired => Ok(uow::recorded(
            OutcomeKind::Denied,
            "APPROVAL_STALE",
            "approval_expired",
            serde_json::json!({ "po_id": spec_po_id.to_string() }),
        )),
    }
}

/// `procurement.po.decide` — the approver's decision; APPROVE commits
/// the budget (hard shortfall parks + WorkItem + recorded denial).
/// `bill:approve`.
pub async fn decide_po(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PoDecideSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = po_decide_envelope(ctx, idempotency_key, &spec);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::decide(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            po_decide_result(out, spec.po_id).map_err(ProcurementError::into_command)
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.po.retry_commit` — re-execute a parked (approved)
/// commitment when budget headroom frees. `bill:draft`.
pub async fn retry_commit_po(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PoRetryCommitSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_PO_RETRY,
        idempotency_key,
        serde_json::json!({ "po_id": spec.po_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::retry_commit(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            po_decide_result(out, spec.po_id).map_err(ProcurementError::into_command)
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.po.cancel` — release only outstanding commitments;
/// received/billed quantities are never touched. `bill:draft`.
pub async fn cancel_po(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PoCancelSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_PO_CANCEL,
        idempotency_key,
        serde_json::json!({
            "po_id": spec.po_id.to_string(),
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "po_line_id": l.po_line_id.to_string(),
                "cancel_qty": l.cancel_qty.to_string(),
            })).collect::<Vec<_>>(),
            "reason": spec.reason,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::cancel(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "po": po_json(&out.po),
                    "released_amount": money(&out.released_amount),
                }),
                vec![bid("PROC_PO", out.po.po_id)],
                vec![effect(
                    EFFECT_PO,
                    "po:0".into(),
                    out.po.book_id,
                    Some(out.po.po_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

// ---------------------------------------------------------------------------
// receipts
// ---------------------------------------------------------------------------

/// `procurement.receipt.record` — a goods receipt / service acceptance
/// / return against an approved PO. Dedupes on the physical document
/// identity; an over-ceiling receipt parks PENDING_TOLERANCE.
/// `bill:draft`.
pub async fn record_receipt(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReceiptRecordSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_RECEIPT_RECORD,
        idempotency_key,
        serde_json::json!({
            "po_id": spec.po_id.to_string(),
            "doc_kind": spec.doc_kind,
            "receipt_ref": spec.receipt_ref,
            "doc_date": spec.doc_date.to_db_string(),
            "evidence_id": opt_u(spec.evidence_id),
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "po_line_id": l.po_line_id.to_string(),
                "quantity": l.quantity.to_string(),
            })).collect::<Vec<_>>(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = receipts::record(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            let mut bids = Vec::new();
            let mut effects = Vec::new();
            if let Some(r) = &out.receipt {
                bids.push(bid("PROC_RECEIPT", r.receipt_id));
                effects.push(effect(
                    EFFECT_RECEIPT,
                    "receipt:0".into(),
                    None,
                    Some(r.receipt_id.to_string()),
                ));
            }
            if let Some(wi) = out.work_item_id {
                bids.push(bid("WORK_ITEM", wi));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    None,
                    Some(wi.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "receipt": out.receipt.as_ref().map(receipt_json),
                    "lines": out.lines.iter().map(receipt_line_json).collect::<Vec<_>>(),
                    "deduplicated": out.deduplicated,
                    "conflict": out.conflict,
                    "work_item_id": opt_u(out.work_item_id),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.receipt.receive` — record a goods receipt, service acceptance
/// or return and, in the same transaction, put its stock lines into stock and
/// account for every other line in GRNI (or, for a return, take the stock out
/// and relieve GRNI). A receipt over its tolerance, a repeat and a conflict
/// write no stock and no journal. `bill:draft` and `journal:post`.
pub async fn receive_receipt(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReceiptReceiveSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_DRAFT)?;
    require(ctx, capability::JOURNAL_POST)?;
    let r = &spec.record;
    let mut env = envelope(
        ctx,
        OP_RECEIPT_RECEIVE,
        idempotency_key,
        serde_json::json!({
            "po_id": r.po_id.to_string(),
            "doc_kind": r.doc_kind,
            "receipt_ref": r.receipt_ref,
            "doc_date": r.doc_date.to_db_string(),
            "evidence_id": opt_u(r.evidence_id),
            "lines": r.lines.iter().map(|l| serde_json::json!({
                "po_line_id": l.po_line_id.to_string(),
                "quantity": l.quantity.to_string(),
            })).collect::<Vec<_>>(),
            "warehouse_id": opt_u(spec.warehouse_id),
            "location_id": opt_u(spec.location_id),
            "book_id": spec.book_id.to_string(),
            "grni_account_number": spec.grni_account_number,
            "stock_adjustment_account_number": spec.stock_adjustment_account_number,
        }),
    );
    env.posting = Some(PostingScope {
        accounting_date: r.doc_date,
        book_ids: vec![spec.book_id],
    });
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = receiving::receive_goods(tx, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            let mut bids = Vec::new();
            let mut effects = Vec::new();
            if let Some(r) = &out.record.receipt {
                bids.push(bid("PROC_RECEIPT", r.receipt_id));
                effects.push(effect(
                    EFFECT_RECEIPT,
                    "receipt:0".into(),
                    Some(spec.book_id),
                    Some(r.receipt_id.to_string()),
                ));
            }
            if let Some(wi) = out.record.work_item_id {
                bids.push(bid("WORK_ITEM", wi));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    None,
                    Some(wi.to_string()),
                ));
            }
            for m in &out.movements {
                bids.push(bid("INV_MOVEMENT", m));
                effects.push(effect(
                    EFFECT_MOVEMENT,
                    format!("movement:{m}"),
                    Some(spec.book_id),
                    Some(m.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "receipt": out.record.receipt.as_ref().map(receipt_json),
                    "lines": out.record.lines.iter().map(receipt_line_json).collect::<Vec<_>>(),
                    "deduplicated": out.record.deduplicated,
                    "conflict": out.record.conflict,
                    "work_item_id": opt_u(out.record.work_item_id),
                    "processed": out.processed,
                    "stocked": !out.movements.is_empty(),
                    "movements": out.movements.iter().map(|m| m.to_string()).collect::<Vec<_>>(),
                    "journals": out.journals.iter().map(|(id, number)| serde_json::json!({
                        "journal_id": id.to_string(),
                        "journal_number": number,
                    })).collect::<Vec<_>>(),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.receipt.decide_tolerance` — an approver resolves a
/// parked over-receipt: APPROVE posts the document (raising each
/// flagged line's ceiling); REJECT terminalizes it. `bill:approve`.
pub async fn decide_receipt_tolerance(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReceiptToleranceDecideSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_RECEIPT_DECIDE,
        idempotency_key,
        serde_json::json!({
            "receipt_id": spec.receipt_id.to_string(),
            "decision": spec.decision,
            "reason": spec.reason,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = receipts::decide_tolerance(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "receipt": receipt_json(&out.receipt),
                    "po": po_json(&out.po),
                }),
                vec![
                    bid("PROC_RECEIPT", out.receipt.receipt_id),
                    bid("PROC_PO", out.po.po_id),
                ],
                vec![
                    effect(
                        EFFECT_RECEIPT,
                        "receipt:0".into(),
                        None,
                        Some(out.receipt.receipt_id.to_string()),
                    ),
                    effect(
                        EFFECT_PO,
                        "po:0".into(),
                        out.po.book_id,
                        Some(out.po.po_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

// ---------------------------------------------------------------------------
// billing hooks (O04 matching / C05 settlements call these)
// ---------------------------------------------------------------------------

/// `procurement.po.mark_billed` — cover net-received quantities by
/// bill; `accrued → invoiced`. `bill:post`.
pub async fn mark_po_billed(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MarkBilledSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::BILL_POST)?;
    let env = envelope(
        ctx,
        OP_PO_MARK_BILLED,
        idempotency_key,
        serde_json::json!({
            "po_id": spec.po_id.to_string(),
            "invoice_ref": spec.invoice_ref,
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "po_line_id": l.po_line_id.to_string(),
                "billed_qty": l.billed_qty.to_string(),
            })).collect::<Vec<_>>(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = billing::mark_billed(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "po": po_json(&out.po),
                    "deduplicated_lines": out.deduplicated_lines.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
                }),
                vec![bid("PROC_PO", out.po.po_id)],
                vec![effect(
                    EFFECT_PO,
                    "po:0".into(),
                    out.po.book_id,
                    Some(out.po.po_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

/// `procurement.po.mark_paid` — cover billed value by settlement;
/// `invoiced → paid`. `payment:record`.
pub async fn mark_po_paid(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MarkPaidSpec,
) -> Result<Execution, ProcurementError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let env = envelope(
        ctx,
        OP_PO_MARK_PAID,
        idempotency_key,
        serde_json::json!({
            "po_id": spec.po_id.to_string(),
            "settlement_ref": spec.settlement_ref,
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "po_line_id": l.po_line_id.to_string(),
                "paid_amount": crate::render::format_money(&l.paid_amount),
            })).collect::<Vec<_>>(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = billing::mark_paid(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProcurementError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "po": po_json(&out.po),
                    "deduplicated_lines": out.deduplicated_lines.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
                }),
                vec![bid("PROC_PO", out.po.po_id)],
                vec![effect(
                    EFFECT_PO,
                    "po:0".into(),
                    out.po.book_id,
                    Some(out.po.po_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProcurementError::from)
}

// ---------------------------------------------------------------------------
// reads (`party:read`)
// ---------------------------------------------------------------------------

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, ProcurementError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, ProcurementError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(ProcurementError::from)?;
            f(tx).await
        })
    })
    .await
}

#[derive(Debug)]
pub struct RequisitionDetail {
    pub requisition: Requisition,
    pub lines: Vec<RequisitionLine>,
    pub events: Vec<RequisitionEvent>,
}

/// `procurement.requisition.get`.
pub async fn get_requisition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    requisition_id: Uuid,
) -> Result<Option<RequisitionDetail>, ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(r) = rows::get_requisition(tx, &entity_id, &requisition_id).await? else {
                return Ok(None);
            };
            let lines = rows::list_requisition_lines(tx, &r.requisition_id).await?;
            let events = rows::list_requisition_events(tx, &r.requisition_id).await?;
            Ok(Some(RequisitionDetail {
                requisition: r,
                lines,
                events,
            }))
        })
    })
    .await
}

/// `procurement.requisition.list` — lifecycle-filtered keyset read so
/// inspectors/pickers never require a pasted UUID.
pub async fn list_requisitions(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    filter: rows::RequisitionFilter,
) -> Result<(Vec<Requisition>, Option<String>), ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let items = rows::list_requisitions(tx, &entity_id, &filter).await?;
            let next = if items.len() as i64 == filter.limit.clamp(1, 200) {
                items.last().map(|r| r.requisition_id.to_string())
            } else {
                None
            };
            Ok((items, next))
        })
    })
    .await
}

#[derive(Debug)]
pub struct PoDetail {
    pub po: PurchaseOrder,
    pub lines: Vec<PoLine>,
    pub events: Vec<PoEvent>,
}

/// `procurement.po.get` — the PO plus lines and the lifecycle journal.
pub async fn get_po(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    po_id: Uuid,
) -> Result<Option<PoDetail>, ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(po) = rows::get_po(tx, &entity_id, &po_id).await? else {
                return Ok(None);
            };
            let lines = rows::list_po_lines(tx, &po.po_id).await?;
            let events = rows::list_po_events(tx, &po.po_id).await?;
            Ok(Some(PoDetail { po, lines, events }))
        })
    })
    .await
}

/// `procurement.po.list` — lifecycle/party-filtered keyset read.
pub async fn list_pos(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    filter: rows::PoFilter,
) -> Result<Vec<PurchaseOrder>, ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { rows::list_pos(tx, &entity_id, &filter).await })
    })
    .await
}

#[derive(Debug)]
pub struct ReceiptDetail {
    pub receipt: Receipt,
    pub lines: Vec<ReceiptLine>,
    pub events: Vec<ReceiptEvent>,
}

/// `procurement.receipt.get`.
pub async fn get_receipt(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    receipt_id: Uuid,
) -> Result<Option<ReceiptDetail>, ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(r) = rows::get_receipt(tx, &entity_id, &receipt_id).await? else {
                return Ok(None);
            };
            let lines = rows::list_receipt_lines(tx, &r.receipt_id).await?;
            let events = rows::list_receipt_events(tx, &r.receipt_id).await?;
            Ok(Some(ReceiptDetail {
                receipt: r,
                lines,
                events,
            }))
        })
    })
    .await
}

/// `procurement.po.receipts` — every receipt document on the PO.
pub async fn list_po_receipts(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    po_id: Uuid,
) -> Result<Vec<Receipt>, ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { rows::list_po_receipts(tx, &entity_id, &po_id).await })
    })
    .await
}

#[derive(Debug)]
pub struct BudgetDetail {
    pub budget: Budget,
    pub events: Vec<BudgetEvent>,
}

/// `procurement.budget.get` — the budget plus its stage journal.
pub async fn get_budget(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    budget_id: Uuid,
) -> Result<Option<BudgetDetail>, ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(b) = rows::get_budget(tx, &entity_id, &budget_id).await? else {
                return Ok(None);
            };
            let events = rows::list_budget_events(tx, &b.budget_id).await?;
            Ok(Some(BudgetDetail { budget: b, events }))
        })
    })
    .await
}

/// `procurement.budget.list`.
pub async fn list_budgets(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    filter: rows::BudgetFilter,
) -> Result<Vec<Budget>, ProcurementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { rows::list_budgets(tx, &entity_id, &filter).await })
    })
    .await
}
