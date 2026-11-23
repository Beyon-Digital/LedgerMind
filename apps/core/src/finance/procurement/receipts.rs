//! Receipts — goods receipts, service acceptances, and returns.
//!
//! `record` dedupes on the physical document identity (po + doc_kind +
//! normalized vendor ref): a resubmission of the same facts converges
//! (`deduplicated`), different facts under the same ref park a required
//! `procurement.receipt_conflict` WorkItem. A posted RECEIPT accrues
//! each line's value (`committed → accrued`) and moves the PO toward
//! RECEIVED; a RETURN unwinds un-billed received quantity
//! (`accrued → committed`). A receipt line over its PO line's
//! receivable ceiling parks the WHOLE receipt `PENDING_TOLERANCE`
//! (nothing applies) with a required `procurement.over_receipt`
//! WorkItem — `decide_tolerance` (an approver) posts or rejects it.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{CurrencyCode, Quantity, UnitPrice};
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

use super::budget;
use super::digest;
use super::error::ProcurementError;
use super::rows;
use super::types::*;

const SOURCE_KIND: &str = "proc_receipts";

// ---------------------------------------------------------------------------
// record
// ---------------------------------------------------------------------------

pub struct RecordOutcome {
    /// `Some` when the document was recorded (or deduped); `None` when a
    /// ref collision parked a conflict WorkItem instead.
    pub receipt: Option<Receipt>,
    pub lines: Vec<ReceiptLine>,
    pub deduplicated: bool,
    /// Same ref, different material — the parked conflict.
    pub conflict: bool,
    pub work_item_id: Option<Uuid>,
}

/// `procurement.receipt.record` — one vendor delivery note / service
/// acceptance / return note against a PO. `bill:draft`.
pub async fn record(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReceiptRecordSpec,
) -> Result<RecordOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let doc_kind = ReceiptDocKind::parse(&spec.doc_kind)
        .ok_or_else(|| ProcurementError::forbidden("doc_kind_invalid"))?;
    let ref_norm = spec.receipt_ref.trim().to_uppercase();
    if ref_norm.is_empty() || ref_norm.len() > 127 {
        return Err(ProcurementError::forbidden("receipt_ref_invalid"));
    }
    if spec.lines.is_empty() {
        return Err(ProcurementError::forbidden("lines_required"));
    }
    // One line per PO line — duplicates are an input defect.
    let mut seen = std::collections::HashSet::new();
    for l in &spec.lines {
        if !seen.insert(l.po_line_id) {
            return Err(ProcurementError::forbidden("duplicate_po_line"));
        }
        if l.quantity <= Decimal::ZERO {
            return Err(ProcurementError::forbidden("quantity_nonpositive"));
        }
    }

    let po = rows::get_po_for_update(tx, &entity_id, &spec.po_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", spec.po_id))?;
    if !po.lifecycle.is_receivable() {
        return Err(ProcurementError::forbidden(format!(
            "po_not_receivable:{}",
            po.lifecycle.as_str()
        )));
    }

    // Dedupe on the physical document identity.
    if let Some(existing) =
        rows::get_receipt_by_ref(tx, &entity_id, &po.po_id, doc_kind, &ref_norm).await?
    {
        let existing_lines = rows::list_receipt_lines(tx, &existing.receipt_id).await?;
        let mut want: Vec<(Uuid, Decimal)> = spec
            .lines
            .iter()
            .map(|l| (l.po_line_id, l.quantity))
            .collect();
        want.sort();
        let mut got: Vec<(Uuid, Decimal)> = existing_lines
            .iter()
            .map(|l| (l.po_line_id, l.quantity))
            .collect();
        got.sort();
        if want == got {
            return Ok(RecordOutcome {
                receipt: Some(existing),
                lines: existing_lines,
                deduplicated: true,
                conflict: false,
                work_item_id: None,
            });
        }
        // Same ref, different facts — park a required conflict review.
        let (item, _d) = workitem::create(
            tx,
            ctx,
            &NewWorkItem {
                item_type: "procurement.receipt_conflict".to_string(),
                book_id: po.book_id.or_else(|| ctx.book_id()),
                source_kind: Some(SOURCE_KIND.to_string()),
                source_id: Some(existing.receipt_id.to_string()),
                source_version: Some(existing.row_version),
                title_key: "procurement.receipt.conflict".to_string(),
                safe_parameters: serde_json::json!({
                    "po_id": po.po_id.to_string(),
                    "receipt_id": existing.receipt_id.to_string(),
                    "receipt_ref": spec.receipt_ref,
                    "doc_kind": doc_kind.as_str(),
                    "existing_lines": existing_lines.iter().map(|l| serde_json::json!({
                        "po_line_id": l.po_line_id.to_string(),
                        "quantity": l.quantity.to_string(),
                    })).collect::<Vec<_>>(),
                    "attempted_lines": spec.lines.iter().map(|l| serde_json::json!({
                        "po_line_id": l.po_line_id.to_string(),
                        "quantity": l.quantity.to_string(),
                    })).collect::<Vec<_>>(),
                }),
                reason_code: Some("RECEIPT_REF_CONFLICT".to_string()),
                priority: 60,
                due_at: None,
                queue: "procurement".to_string(),
                available_actions: serde_json::json!([]),
                blocked_reasons: serde_json::json!([]),
                evidence_refs: serde_json::json!([]),
                required: true,
                dedupe_key: digest::receipt_conflict_key(
                    &entity_id,
                    &po.po_id,
                    doc_kind.as_str(),
                    &ref_norm,
                ),
            },
        )
        .await
        .map_err(ProcurementError::from)?;
        return Ok(RecordOutcome {
            receipt: None,
            lines: vec![],
            deduplicated: false,
            conflict: true,
            work_item_id: Some(item.work_item_id),
        });
    }

    // Lock every PO line in deterministic seq order — stable lock order
    // across commands on the same aggregate.
    let po_lines = rows::list_po_lines_for_update(tx, &po.po_id).await?;
    let currency = CurrencyCode::parse(&po.currency)
        .map_err(|_| ProcurementError::dependency("currency_decode"))?;

    // Evaluate + materialize each line before touching the aggregate.
    let receipt_id = digest::receipt_identity(&entity_id, &po.po_id, doc_kind.as_str(), &ref_norm);
    let mut lines = Vec::with_capacity(spec.lines.len());
    let mut breached: Vec<(&PoLine, Decimal)> = Vec::new();
    for (i, l) in spec.lines.iter().enumerate() {
        let seq = (i + 1) as i32;
        let po_line = po_lines
            .iter()
            .find(|p| p.po_line_id == l.po_line_id)
            .ok_or_else(|| ProcurementError::not_found("proc_po_lines", l.po_line_id))?;
        let price = UnitPrice::new(po_line.unit_price, currency).map_err(ProcurementError::from)?;
        let qty = Quantity::new(l.quantity).map_err(ProcurementError::from)?;
        let ext = price.extended(&qty).map_err(ProcurementError::from)?;
        match doc_kind {
            ReceiptDocKind::Receipt => {
                let kind = match po_line.line_kind {
                    LineKind::Goods => ReceiptLineKind::GoodsReceipt,
                    LineKind::Service => ReceiptLineKind::ServiceAcceptance,
                };
                let new_received = po_line.received_qty + l.quantity;
                if new_received > po_line.receivable_ceiling {
                    breached.push((po_line, new_received));
                }
                lines.push(ReceiptLine {
                    receipt_line_id: digest::receipt_line_identity(&receipt_id, &l.po_line_id),
                    entity_id,
                    receipt_id,
                    po_line_id: l.po_line_id,
                    seq,
                    kind,
                    quantity: l.quantity,
                    unit_price: po_line.unit_price,
                    value_amount: ext.amount.amount(),
                });
            }
            ReceiptDocKind::Return => {
                if po_line.line_kind != LineKind::Goods {
                    return Err(ProcurementError::forbidden("service_not_returnable"));
                }
                // Returns can only unwind un-billed received quantity —
                // billed goods must be corrected at the bill (O04).
                let returnable = po_line.received_qty - po_line.returned_qty - po_line.billed_qty;
                if l.quantity > returnable {
                    return Err(ProcurementError::insufficient_residual(format!(
                        "return_exceeds:{}:{}",
                        returnable, l.quantity
                    )));
                }
                lines.push(ReceiptLine {
                    receipt_line_id: digest::receipt_line_identity(&receipt_id, &l.po_line_id),
                    entity_id,
                    receipt_id,
                    po_line_id: l.po_line_id,
                    seq,
                    kind: ReceiptLineKind::GoodsReturn,
                    quantity: l.quantity,
                    unit_price: po_line.unit_price,
                    value_amount: ext.amount.amount(),
                });
            }
        }
    }

    let principal = ctx.principal();
    let mut receipt = Receipt {
        receipt_id,
        entity_id,
        po_id: po.po_id,
        doc_kind,
        receipt_ref: spec.receipt_ref.clone(),
        ref_norm,
        doc_date: spec.doc_date,
        recorded_by_id: principal.id(),
        recorded_by_kind: principal.kind_str().to_string(),
        lifecycle: if breached.is_empty() {
            ReceiptLifecycle::Posted
        } else {
            ReceiptLifecycle::PendingTolerance
        },
        tolerance_work_item_id: None,
        evidence_id: spec.evidence_id,
        decided_by_id: None,
        decided_at: None,
        decided_command_id: None,
        event_seq: 1,
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    receipt = rows::insert_receipt(tx, &receipt).await?;
    for line in &lines {
        rows::insert_receipt_line(tx, line).await?;
    }
    rows::insert_receipt_event(
        tx,
        &entity_id,
        &receipt_id,
        1,
        if breached.is_empty() {
            ReceiptEventKind::Posted
        } else {
            ReceiptEventKind::PendingTolerance
        },
        &serde_json::json!({
            "doc_kind": doc_kind.as_str(),
            "receipt_ref": spec.receipt_ref,
            "line_count": lines.len(),
            "breached_po_lines": breached.iter().map(|(p, n)| serde_json::json!({
                "po_line_id": p.po_line_id.to_string(),
                "new_received": n.to_string(),
                "ceiling": p.receivable_ceiling.to_string(),
            })).collect::<Vec<_>>(),
        }),
        &inv.command_id,
        &digest::receipt_event_identity(&inv.command_id, "recorded"),
    )
    .await?;

    if !breached.is_empty() {
        // Park: nothing applies until an approver decides.
        let (item, _d) = workitem::create(
            tx,
            ctx,
            &NewWorkItem {
                item_type: "procurement.over_receipt".to_string(),
                book_id: po.book_id.or_else(|| ctx.book_id()),
                source_kind: Some(SOURCE_KIND.to_string()),
                source_id: Some(receipt_id.to_string()),
                source_version: Some(1),
                title_key: "procurement.receipt.over_receipt".to_string(),
                safe_parameters: serde_json::json!({
                    "po_id": po.po_id.to_string(),
                    "receipt_id": receipt_id.to_string(),
                    "breached_po_lines": breached.iter().map(|(p, n)| serde_json::json!({
                        "po_line_id": p.po_line_id.to_string(),
                        "new_received": n.to_string(),
                        "ceiling": p.receivable_ceiling.to_string(),
                    })).collect::<Vec<_>>(),
                }),
                reason_code: Some("OVER_RECEIPT_TOLERANCE".to_string()),
                priority: 60,
                due_at: None,
                queue: "procurement".to_string(),
                available_actions: serde_json::json!(["approve", "reject"]),
                blocked_reasons: serde_json::json!([]),
                evidence_refs: serde_json::json!([]),
                required: true,
                dedupe_key: digest::over_receipt_key(&receipt_id),
            },
        )
        .await
        .map_err(ProcurementError::from)?;
        let seq = receipt.event_seq + 1;
        receipt = rows::set_receipt_work_item(tx, &receipt, &item.work_item_id, seq).await?;
        for (po_line, new_received) in &breached {
            rows::apply_po_line_counters(
                tx,
                &po_line.po_line_id,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Some(BreachState::Flagged),
                Some(item.work_item_id),
                None,
            )
            .await?;
            let _ = new_received;
        }
        return Ok(RecordOutcome {
            receipt: Some(receipt),
            lines,
            deduplicated: false,
            conflict: false,
            work_item_id: Some(item.work_item_id),
        });
    }

    // Post: apply quantities + budget accrual/unaccrual per line.
    let mut po_seq = po.event_seq;
    for (line, po_line) in lines.iter().zip(ordered_po_lines(&po_lines, &lines)) {
        match doc_kind {
            ReceiptDocKind::Receipt => {
                if let Some(budget_id) = po.budget_id {
                    accrue_line_value(
                        tx,
                        &entity_id,
                        &budget_id,
                        &po,
                        po_line,
                        line,
                        &inv.command_id,
                    )
                    .await?;
                }
                rows::apply_po_line_counters(
                    tx,
                    &po_line.po_line_id,
                    line.quantity,
                    Decimal::ZERO,
                    Decimal::ZERO,
                    Decimal::ZERO,
                    Decimal::ZERO,
                    Decimal::ZERO,
                    None,
                    None,
                    None,
                )
                .await?;
            }
            ReceiptDocKind::Return => {
                if let Some(budget_id) = po.budget_id {
                    budget::unaccrue(
                        tx,
                        &entity_id,
                        &budget_id,
                        line.value_amount,
                        &po.currency,
                        &line.receipt_line_id,
                        &inv.command_id,
                    )
                    .await?;
                }
                rows::apply_po_line_counters(
                    tx,
                    &po_line.po_line_id,
                    Decimal::ZERO,
                    line.quantity,
                    Decimal::ZERO,
                    Decimal::ZERO,
                    Decimal::ZERO,
                    Decimal::ZERO,
                    None,
                    None,
                    None,
                )
                .await?;
            }
        }
    }

    // Recompute the PO's lifecycle + committed-stage mirror from the
    // post-apply lines — never a delta.
    let lines_now = rows::list_po_lines(tx, &po.po_id).await?;
    let all_received = lines_now.iter().all(|l| l.net_received() >= l.ordered_qty);
    let new_lifecycle = if all_received {
        PoLifecycle::Received
    } else {
        PoLifecycle::PartiallyReceived
    };
    let committed_after = outstanding_value(&lines_now)?;
    po_seq += 1;
    rows::insert_po_event(
        tx,
        &entity_id,
        &po.po_id,
        po_seq,
        match doc_kind {
            ReceiptDocKind::Receipt => PoEventKind::ReceiptPosted,
            ReceiptDocKind::Return => PoEventKind::ReturnPosted,
        },
        &serde_json::json!({
            "receipt_id": receipt_id.to_string(),
            "receipt_ref": spec.receipt_ref,
            "line_count": lines.len(),
        }),
        &inv.command_id,
        &digest::po_event_identity(&inv.command_id, "receipt_posted"),
    )
    .await?;
    if new_lifecycle != po.lifecycle {
        po_seq += 1;
        rows::insert_po_event(
            tx,
            &entity_id,
            &po.po_id,
            po_seq,
            if new_lifecycle == PoLifecycle::Received {
                PoEventKind::Received
            } else {
                PoEventKind::ReceiptPosted
            },
            &serde_json::json!({ "receipt_id": receipt_id.to_string() }),
            &inv.command_id,
            &digest::po_event_identity(&inv.command_id, "lifecycle"),
        )
        .await?;
    }
    rows::update_po(
        tx,
        &po,
        new_lifecycle,
        po.billing_state,
        committed_after,
        po.approval_id,
        po.request_nonce,
        None,
        po_seq,
    )
    .await?;

    Ok(RecordOutcome {
        receipt: Some(receipt),
        lines,
        deduplicated: false,
        conflict: false,
        work_item_id: None,
    })
}

/// Line→PO-line join in receipt-line order.
fn ordered_po_lines<'a>(po_lines: &'a [PoLine], receipt_lines: &[ReceiptLine]) -> Vec<&'a PoLine> {
    receipt_lines
        .iter()
        .map(|rl| {
            po_lines
                .iter()
                .find(|p| p.po_line_id == rl.po_line_id)
                .expect("validated above")
        })
        .collect()
}

/// Σ outstanding × unit_price — the committed-stage mirror.
pub(crate) fn outstanding_value(lines: &[PoLine]) -> Result<Decimal, ProcurementError> {
    lines.iter().try_fold(Decimal::ZERO, |acc, l| {
        let v = l
            .outstanding()
            .checked_mul(l.unit_price)
            .ok_or_else(|| ProcurementError::forbidden("outstanding_overflow"))?;
        acc.checked_add(v)
            .ok_or_else(|| ProcurementError::forbidden("outstanding_overflow"))
    })
}

/// `COMMITTED → ACCRUED` for one posted receipt line. When the posted
/// value exceeds the line's outstanding commitment (a within-ceiling or
/// tolerance-approved over-receipt above `ordered_qty`), the excess was
/// never committed — it draws from available headroom via
/// `commit_over_receipt` first, so COMMITTED never goes negative and
/// the extra obligation is still budget-checked.
async fn accrue_line_value(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    po: &PurchaseOrder,
    po_line: &PoLine,
    line: &ReceiptLine,
    command_id: &Uuid,
) -> Result<(), ProcurementError> {
    let committed_headroom = po_line
        .outstanding()
        .checked_mul(po_line.unit_price)
        .ok_or_else(|| ProcurementError::forbidden("outstanding_overflow"))?;
    if line.value_amount > committed_headroom {
        budget::commit_over_receipt(
            tx,
            entity_id,
            budget_id,
            line.value_amount - committed_headroom,
            &po.currency,
            &line.receipt_line_id,
            command_id,
        )
        .await?;
    }
    budget::accrue(
        tx,
        entity_id,
        budget_id,
        line.value_amount,
        &po.currency,
        &line.receipt_line_id,
        command_id,
    )
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// decide_tolerance — the approver resolves a parked over-receipt
// ---------------------------------------------------------------------------

pub struct ToleranceOutcome {
    pub receipt: Receipt,
    pub po: PurchaseOrder,
}

/// `procurement.receipt.decide_tolerance` — APPROVE posts every parked
/// line (raising each flagged line's ceiling to its new received
/// quantity); REJECT terminalizes the receipt with nothing applied.
/// `bill:approve`.
pub async fn decide_tolerance(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReceiptToleranceDecideSpec,
) -> Result<ToleranceOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let receipt = rows::get_receipt_for_update(tx, &entity_id, &spec.receipt_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_receipts", spec.receipt_id))?;
    if receipt.lifecycle != ReceiptLifecycle::PendingTolerance {
        return Err(ProcurementError::forbidden(format!(
            "receipt_not_pending:{}",
            receipt.lifecycle.as_str()
        )));
    }
    let po = rows::get_po_for_update(tx, &entity_id, &receipt.po_id)
        .await?
        .ok_or_else(|| ProcurementError::dependency("po_missing"))?;

    let decision = spec.decision.trim().to_uppercase();
    if !matches!(decision.as_str(), "APPROVE" | "REJECT") {
        return Err(ProcurementError::forbidden("decision_invalid"));
    }
    let approve = decision == "APPROVE";

    let lines = rows::list_receipt_lines(tx, &receipt.receipt_id).await?;
    let po_lines = rows::list_po_lines_for_update(tx, &po.po_id).await?;

    let mut new_lifecycle = po.lifecycle;
    let mut committed_after = po.committed_amount;
    let mut seq = receipt.event_seq;

    if approve {
        for rl in &lines {
            let po_line = po_lines
                .iter()
                .find(|p| p.po_line_id == rl.po_line_id)
                .ok_or_else(|| ProcurementError::dependency("po_line_missing"))?;
            let new_received = po_line.received_qty + rl.quantity;
            if let Some(budget_id) = po.budget_id {
                accrue_line_value(
                    tx,
                    &entity_id,
                    &budget_id,
                    &po,
                    po_line,
                    rl,
                    &inv.command_id,
                )
                .await?;
            }
            // Raise the ceiling to the approved received quantity and mark
            // the breach approved. Only a line the receipt flagged has a
            // breach to resolve: a line of the same receipt that stayed
            // inside its ceiling keeps its state.
            rows::apply_po_line_counters(
                tx,
                &rl.po_line_id,
                rl.quantity,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                (po_line.breach_state == BreachState::Flagged).then_some(BreachState::Approved),
                None,
                Some(new_received),
            )
            .await?;
        }
        let lines_now = rows::list_po_lines(tx, &po.po_id).await?;
        let all_received = lines_now.iter().all(|l| l.net_received() >= l.ordered_qty);
        new_lifecycle = if all_received {
            PoLifecycle::Received
        } else {
            PoLifecycle::PartiallyReceived
        };
        committed_after = outstanding_value(&lines_now)?;
    } else {
        // Rejected — flagged lines resolve REJECTED; nothing applied.
        for rl in &lines {
            let flagged = po_lines
                .iter()
                .find(|p| p.po_line_id == rl.po_line_id)
                .is_some_and(|p| p.breach_state == BreachState::Flagged);
            rows::apply_po_line_counters(
                tx,
                &rl.po_line_id,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                flagged.then_some(BreachState::Rejected),
                None,
                None,
            )
            .await?;
        }
    }

    seq += 1;
    rows::insert_receipt_event(
        tx,
        &entity_id,
        &receipt.receipt_id,
        seq,
        if approve {
            ReceiptEventKind::Approved
        } else {
            ReceiptEventKind::Rejected
        },
        &serde_json::json!({
            "decision": decision,
            "reason": spec.reason,
            "decided_by": ctx.principal().id().to_string(),
        }),
        &inv.command_id,
        &digest::receipt_event_identity(&inv.command_id, "decided"),
    )
    .await?;
    let receipt = rows::decide_receipt_row(
        tx,
        &receipt,
        if approve {
            ReceiptLifecycle::Posted
        } else {
            ReceiptLifecycle::Rejected
        },
        &ctx.principal().id(),
        &inv.command_id,
        seq,
    )
    .await?;

    // PO journal + lifecycle.
    let mut po_seq = po.event_seq;
    po_seq += 1;
    rows::insert_po_event(
        tx,
        &entity_id,
        &po.po_id,
        po_seq,
        PoEventKind::ToleranceResolved,
        &serde_json::json!({
            "receipt_id": receipt.receipt_id.to_string(),
            "decision": decision,
        }),
        &inv.command_id,
        &digest::po_event_identity(&inv.command_id, "tolerance_resolved"),
    )
    .await?;
    if new_lifecycle != po.lifecycle {
        po_seq += 1;
        rows::insert_po_event(
            tx,
            &entity_id,
            &po.po_id,
            po_seq,
            if new_lifecycle == PoLifecycle::Received {
                PoEventKind::Received
            } else {
                PoEventKind::ReceiptPosted
            },
            &serde_json::json!({ "receipt_id": receipt.receipt_id.to_string() }),
            &inv.command_id,
            &digest::po_event_identity(&inv.command_id, "lifecycle"),
        )
        .await?;
    }
    let po = rows::update_po(
        tx,
        &po,
        new_lifecycle,
        po.billing_state,
        committed_after,
        po.approval_id,
        po.request_nonce,
        None,
        po_seq,
    )
    .await?;
    Ok(ToleranceOutcome { receipt, po })
}
