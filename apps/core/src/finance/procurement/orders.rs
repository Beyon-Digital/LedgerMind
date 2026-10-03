//! Purchase-order lifecycle — the commitment aggregate (§13.2: "a PO is
//! a commitment, not an expense"). Approval moves budget into
//! `COMMITTED` and produces ZERO ledger effect; the row's counters and
//! the budget journal carry the whole story.
//!
//! Flow: `create` (DRAFT) → `submit` (bound P10 approval) → `decide`
//! (APPROVE commits the budget — a converted PO first releases the
//! requisition's RESERVED hold, then commits the actual total, so the
//! two holds never overlap the pipeline at once; a hard shortfall parks
//! the PO SUBMITTED + required WorkItem + recorded denial) → receipts
//! accrue → `cancel` (releases only the outstanding committed portion —
//! net-received and billed quantities are never touched) → `mark_billed`
//! / `mark_paid` hooks (O04/C05) → CLOSED when resolved + fully billed.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{CurrencyCode, Quantity, UnitPrice};
use crate::finance::workflow::types::{
    ApprovalState, ApprovalStepDecision, NewApproval, NewWorkItem, ObservedFacts,
};
use crate::finance::workflow::{approval, workitem};

use super::budget;
use super::digest;
use super::error::ProcurementError;
use super::requisitions::ceiling_for;
use super::rows;
use super::types::*;

pub const OP_PO_DECIDE: &str = "procurement.po.decide";
const APPROVAL_TTL_SECS: i64 = 7 * 24 * 3600;
const SOURCE_KIND: &str = "proc_purchase_orders";

fn approve_intent_envelope(ctx: &ResolvedExecutionContext, po: &PurchaseOrder) -> CommandEnvelope {
    CommandEnvelope {
        command_type: OP_PO_DECIDE.to_string(),
        contract_version: 1,
        idempotency_key: String::new(),
        entity_id: ctx.entity_id(),
        book_id: po.book_id.or_else(|| ctx.book_id()),
        target: Some(CommandTarget {
            resource_kind: SOURCE_KIND.to_string(),
            resource_id: po.po_id.to_string(),
            expected_version: None,
        }),
        payload: serde_json::json!({
            "po_id": po.po_id.to_string(),
            "requisition_id": po.requisition_id.map(|r| r.to_string()),
            "budget_id": po.budget_id.map(|b| b.to_string()),
            "committed_total": crate::render::format_money(&po.committed_total),
            "currency": po.currency,
        }),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

fn approve_digest(ctx: &ResolvedExecutionContext, po: &PurchaseOrder) -> String {
    approve_intent_envelope(ctx, po).payload_digest()
}

async fn shortfall_work_item(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    po: &PurchaseOrder,
    budget_id: &Uuid,
    remaining: &Decimal,
) -> Result<Uuid, ProcurementError> {
    let (item, _deduped) = workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: "procurement.budget_shortfall".to_string(),
            book_id: po.book_id.or_else(|| ctx.book_id()),
            source_kind: Some(SOURCE_KIND.to_string()),
            source_id: Some(po.po_id.to_string()),
            source_version: Some(po.row_version),
            title_key: "procurement.po.budget_shortfall".to_string(),
            safe_parameters: serde_json::json!({
                "po_id": po.po_id.to_string(),
                "budget_id": budget_id.to_string(),
                "requested": crate::render::format_money(&po.committed_total),
                "remaining": crate::render::format_money(remaining),
                "currency": po.currency,
            }),
            reason_code: Some("INSUFFICIENT_RESIDUAL".to_string()),
            priority: 50,
            due_at: None,
            queue: "procurement".to_string(),
            available_actions: serde_json::json!(["retry_commit", "cancel"]),
            blocked_reasons: serde_json::json!([]),
            evidence_refs: serde_json::json!([]),
            required: true,
            dedupe_key: digest::budget_shortfall_key("po", &po.po_id),
        },
    )
    .await
    .map_err(ProcurementError::from)?;
    Ok(item.work_item_id)
}

// ---------------------------------------------------------------------------
// create — a standalone DRAFT PO (converted POs come through convert)
// ---------------------------------------------------------------------------

pub struct PoCreateOutcome {
    pub po: PurchaseOrder,
    pub lines: Vec<PoLine>,
    pub deduplicated: bool,
}

/// `procurement.po.create` — a DRAFT purchase order. The vendor must
/// carry the VENDOR role; the budget binding validates up front.
pub async fn create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PoCreateSpec,
) -> Result<PoCreateOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    if spec.lines.is_empty() {
        return Err(ProcurementError::forbidden("lines_required"));
    }
    let currency = CurrencyCode::parse(&spec.currency).map_err(ProcurementError::from)?;
    let roles = crate::finance::commercial::master_data::parties::live_roles(tx, spec.party_id)
        .await
        .map_err(ProcurementError::from)?;
    if !roles
        .iter()
        .any(|r| r.role == crate::finance::commercial::master_data::types::PartyRoleKind::Vendor)
    {
        return Err(ProcurementError::forbidden("party_not_vendor"));
    }
    if let Some(budget_id) = &spec.budget_id {
        let budget = rows::get_budget(tx, &entity_id, budget_id)
            .await?
            .ok_or_else(|| ProcurementError::not_found("proc_budgets", budget_id))?;
        if budget.lifecycle != BudgetLifecycle::Active {
            return Err(ProcurementError::forbidden("budget_closed"));
        }
        if budget.currency != currency.as_str() {
            return Err(ProcurementError::forbidden("budget_currency_mismatch"));
        }
    }

    let po_ref_norm = spec
        .po_ref
        .as_ref()
        .map(|r| r.trim().to_uppercase())
        .filter(|r| !r.is_empty());
    if let Some(r) = &po_ref_norm {
        // A supplied ref is a dedupe anchor — collide = conflict.
        let dupe = tx
            .query_one(super::rowutil::stmt(
                "SELECT po_id::text FROM proc_purchase_orders \
                 WHERE entity_id = $1::uuid AND po_ref_norm = $2",
                vec![entity_id.to_string().into(), r.clone().into()],
            ))
            .await?
            .is_some();
        if dupe {
            return Err(ProcurementError::idempotency_conflict(
                "proc_purchase_orders",
                r,
            ));
        }
    }

    let po_id = digest::po_identity(&inv.command_id);
    let deduplicated = rows::get_po(tx, &entity_id, &po_id).await?.is_some();

    let mut committed_total = Decimal::ZERO;
    let mut lines = Vec::with_capacity(spec.lines.len());
    for (i, l) in spec.lines.iter().enumerate() {
        let seq = (i + 1) as i32;
        let line_kind = LineKind::parse(&l.line_kind)
            .ok_or_else(|| ProcurementError::forbidden("line_kind_invalid"))?;
        if l.description.trim().is_empty() || l.description.len() > 512 {
            return Err(ProcurementError::forbidden("description_invalid"));
        }
        let qty = Quantity::new(l.ordered_qty).map_err(ProcurementError::from)?;
        let price = UnitPrice::new(l.unit_price, currency).map_err(ProcurementError::from)?;
        let ext = price.extended(&qty).map_err(ProcurementError::from)?;
        committed_total = committed_total
            .checked_add(ext.amount.amount())
            .ok_or_else(|| ProcurementError::forbidden("total_overflow"))?;
        let ceiling = ceiling_for(l.ordered_qty, l.over_tolerance_pct)?;
        lines.push(PoLine {
            po_line_id: digest::po_line_identity(&po_id, seq),
            entity_id,
            po_id,
            requisition_line_id: l.requisition_line_id,
            seq,
            line_kind,
            description: l.description.trim().to_string(),
            catalog_item_id: l.catalog_item_id,
            uom_code: l.uom_code.clone(),
            ordered_qty: l.ordered_qty,
            unit_price: l.unit_price,
            extended_amount: ext.amount.amount(),
            received_qty: Decimal::ZERO,
            returned_qty: Decimal::ZERO,
            billed_qty: Decimal::ZERO,
            billed_value: Decimal::ZERO,
            paid_value: Decimal::ZERO,
            cancelled_qty: Decimal::ZERO,
            over_tolerance_pct: l.over_tolerance_pct,
            receivable_ceiling: ceiling,
            breach_state: BreachState::None,
            breach_work_item_id: None,
            account_id: l.account_id,
            dimension_set_id: l.dimension_set_id,
            row_version: 1,
        });
    }

    if deduplicated {
        let po = rows::get_po(tx, &entity_id, &po_id)
            .await?
            .ok_or_else(|| ProcurementError::dependency("po_converge"))?;
        let lines = rows::list_po_lines(tx, &po_id).await?;
        return Ok(PoCreateOutcome {
            po,
            lines,
            deduplicated: true,
        });
    }

    let po = PurchaseOrder {
        po_id,
        entity_id,
        book_id: spec.book_id.or_else(|| ctx.book_id()),
        requisition_id: None,
        party_id: spec.party_id,
        budget_id: spec.budget_id,
        po_ref: spec.po_ref.clone(),
        po_ref_norm,
        currency: currency.as_str().to_string(),
        committed_total,
        committed_amount: Decimal::ZERO,
        lifecycle: PoLifecycle::Draft,
        billing_state: BillingState::None,
        approval_id: None,
        request_nonce: 1,
        closed_at: None,
        closed_command_id: None,
        event_seq: 1,
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    let po = rows::insert_po(tx, &po).await?;
    for line in &lines {
        rows::insert_po_line(tx, line).await?;
    }
    rows::insert_po_event(
        tx,
        &entity_id,
        &po_id,
        1,
        PoEventKind::Created,
        &serde_json::json!({
            "party_id": spec.party_id.to_string(),
            "committed_total": crate::render::format_money(&committed_total),
            "currency": currency.as_str(),
            "po_ref": spec.po_ref,
        }),
        &inv.command_id,
        &digest::po_event_identity(&inv.command_id, "created"),
    )
    .await?;
    Ok(PoCreateOutcome {
        po,
        lines,
        deduplicated: false,
    })
}

// ---------------------------------------------------------------------------
// submit — bind the approve intent
// ---------------------------------------------------------------------------

pub struct PoSubmitOutcome {
    pub po: PurchaseOrder,
    pub approval_id: Uuid,
    pub deduplicated: bool,
    pub work_item_id: Option<Uuid>,
}

/// `procurement.po.submit` — DRAFT (or REJECTED re-request) → SUBMITTED
/// with a bound P10 approval. `bill:draft`.
pub async fn submit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PoSubmitSpec,
) -> Result<PoSubmitOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let po = rows::get_po_for_update(tx, &entity_id, &spec.po_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", spec.po_id))?;
    let re_request = matches!(po.lifecycle, PoLifecycle::Rejected);
    if po.lifecycle != PoLifecycle::Draft && !re_request {
        return Err(ProcurementError::forbidden(format!(
            "submit_requires_draft:{}",
            po.lifecycle.as_str()
        )));
    }

    let bound_digest = approve_digest(ctx, &po);
    let prior_terminal = match po.approval_id {
        Some(prior) => match approval::get(tx, &prior)
            .await
            .map_err(ProcurementError::from)?
        {
            Some(row) => matches!(
                row.state,
                ApprovalState::Rejected | ApprovalState::Expired | ApprovalState::Revoked
            ),
            None => false,
        },
        None => false,
    };
    let request_nonce = if re_request && prior_terminal {
        po.request_nonce + 1
    } else {
        po.request_nonce
    };

    let out = approval::request(
        tx,
        ctx,
        &NewApproval {
            operation: OP_PO_DECIDE.to_string(),
            contract_version: 1,
            bound_digest,
            source_kind: Some(SOURCE_KIND.to_string()),
            source_id: Some(po.po_id.to_string()),
            source_version: None,
            amount: Some(crate::render::format_money(&po.committed_total)),
            currency: Some(po.currency.clone()),
            beneficiary_id: Some(po.party_id),
            beneficiary_revision: None,
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({
                "kind": "capability",
                "capability": "bill:approve",
                "quorum": 1,
                "sod": "requester_neq_approver",
            }),
            ttl_secs: Some(APPROVAL_TTL_SECS),
            impact_preview: serde_json::json!({
                "po_id": po.po_id.to_string(),
                "party_id": po.party_id.to_string(),
                "requisition_id": po.requisition_id.map(|r| r.to_string()),
                "budget_id": po.budget_id.map(|b| b.to_string()),
                "committed_total": crate::render::format_money(&po.committed_total),
                "currency": po.currency,
            }),
            proposal_ref: None,
            request_nonce,
            create_work_item: true,
            book_id: po.book_id.or_else(|| ctx.book_id()),
        },
    )
    .await
    .map_err(ProcurementError::from)?;

    let seq = po.event_seq + 1;
    rows::insert_po_event(
        tx,
        &entity_id,
        &po.po_id,
        seq,
        PoEventKind::Submitted,
        &serde_json::json!({
            "approval_id": out.approval.approval_id.to_string(),
            "deduplicated": out.deduplicated,
            "request_nonce": request_nonce,
        }),
        &inv.command_id,
        &digest::po_event_identity(&inv.command_id, "submitted"),
    )
    .await?;
    let updated = rows::update_po(
        tx,
        &po,
        PoLifecycle::Submitted,
        po.billing_state,
        po.committed_amount,
        Some(out.approval.approval_id),
        request_nonce,
        None,
        seq,
    )
    .await?;
    Ok(PoSubmitOutcome {
        po: updated,
        approval_id: out.approval.approval_id,
        deduplicated: out.deduplicated,
        work_item_id: out.work_item_id,
    })
}

// ---------------------------------------------------------------------------
// decide — approve (commit) / reject
// ---------------------------------------------------------------------------

pub enum PoDecideOutcome {
    Applied {
        po: Box<PurchaseOrder>,
        approval_state: ApprovalState,
        /// (denial reason, work_item_id) when the commit shortfell.
        budget_denied: Option<(String, Uuid)>,
    },
    Expired,
}

/// `procurement.po.decide` — the approver's decision. APPROVE commits
/// the budget in the same tx; a hard-limit shortfall parks the PO
/// SUBMITTED with the approval still APPROVED for `retry_commit`.
pub async fn decide(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PoDecideSpec,
) -> Result<PoDecideOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let po = rows::get_po_for_update(tx, &entity_id, &spec.po_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", spec.po_id))?;
    if po.lifecycle != PoLifecycle::Submitted {
        return Err(ProcurementError::forbidden(format!(
            "decide_requires_submitted:{}",
            po.lifecycle.as_str()
        )));
    }
    let approval_id = po
        .approval_id
        .ok_or_else(|| ProcurementError::dependency("po_approval_missing"))?;
    let decision = ApprovalStepDecision::parse(&spec.decision)
        .ok_or_else(|| ProcurementError::forbidden("decision_invalid"))?;

    let out = approval::decide(tx, ctx, inv, &approval_id, decision, spec.reason.as_deref())
        .await
        .map_err(ProcurementError::from)?;

    let approval::DecideOutcome::Applied(approval_row) = out else {
        return Ok(PoDecideOutcome::Expired);
    };

    match approval_row.state {
        ApprovalState::Rejected => {
            // A requisition-sourced PO's rejection frees the
            // requisition's reservation back to headroom.
            release_reservation_for_po(tx, ctx, inv, &po, "po_rejected").await?;
            let seq = po.event_seq + 1;
            rows::insert_po_event(
                tx,
                &entity_id,
                &po.po_id,
                seq,
                PoEventKind::Rejected,
                &serde_json::json!({
                    "approval_id": approval_id.to_string(),
                    "reason": spec.reason,
                }),
                &inv.command_id,
                &digest::po_event_identity(&inv.command_id, "decided"),
            )
            .await?;
            let updated = rows::update_po(
                tx,
                &po,
                PoLifecycle::Rejected,
                po.billing_state,
                po.committed_amount,
                po.approval_id,
                po.request_nonce,
                None,
                seq,
            )
            .await?;
            Ok(PoDecideOutcome::Applied {
                po: Box::new(updated),
                approval_state: ApprovalState::Rejected,
                budget_denied: None,
            })
        }
        ApprovalState::Requested => {
            let seq = po.event_seq + 1;
            rows::insert_po_event(
                tx,
                &entity_id,
                &po.po_id,
                seq,
                PoEventKind::Submitted,
                &serde_json::json!({
                    "approval_id": approval_id.to_string(),
                    "decision": spec.decision,
                    "approval_state": "REQUESTED",
                }),
                &inv.command_id,
                &digest::po_event_identity(&inv.command_id, "decided"),
            )
            .await?;
            Ok(PoDecideOutcome::Applied {
                po: Box::new(po),
                approval_state: ApprovalState::Requested,
                budget_denied: None,
            })
        }
        ApprovalState::Approved => approve_with_commit(tx, ctx, inv, &po, &approval_id).await,
        other => Err(ProcurementError::dependency(format!(
            "decide_state_unexpected:{}",
            other.as_str()
        ))),
    }
}

/// Release the requisition's RESERVED hold when a sourced PO fails to
/// commit (reject/cancel before approval). Idempotent on
/// `release:req:{requisition_id}` — the hold releases exactly once
/// whichever terminal path takes it.
async fn release_reservation_for_po(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    po: &PurchaseOrder,
    cause: &str,
) -> Result<Decimal, ProcurementError> {
    let entity_id = ctx.entity_id();
    let Some(req_id) = po.requisition_id else {
        return Ok(Decimal::ZERO);
    };
    let req = rows::get_requisition_for_update(tx, &entity_id, &req_id)
        .await?
        .ok_or_else(|| ProcurementError::dependency("requisition_missing"))?;
    if req.reserved_amount.is_zero() {
        return Ok(Decimal::ZERO);
    }
    let budget_id = req
        .budget_id
        .ok_or_else(|| ProcurementError::dependency("budget_link_missing"))?;
    budget::release(
        tx,
        &entity_id,
        &budget_id,
        BudgetStage::Reserved,
        req.reserved_amount,
        &req.currency,
        ("REQUISITION", req.requisition_id.to_string()),
        format!("release:req:{}", req.requisition_id),
        serde_json::json!({
            "requisition_id": req.requisition_id.to_string(),
            "po_id": po.po_id.to_string(),
            "cause": cause,
        }),
        &inv.command_id,
    )
    .await?;
    let seq = req.event_seq + 1;
    rows::insert_requisition_event(
        tx,
        &entity_id,
        &req.requisition_id,
        seq,
        RequisitionEventKind::Cancelled,
        &serde_json::json!({
            "cause": cause,
            "po_id": po.po_id.to_string(),
            "released_amount": crate::render::format_money(&req.reserved_amount),
        }),
        &inv.command_id,
        &digest::requisition_event_identity(&inv.command_id, "reservation_released"),
    )
    .await?;
    rows::update_requisition(
        tx,
        &req,
        req.lifecycle,
        req.approval_id,
        req.request_nonce,
        Decimal::ZERO,
        req.converted_po_id,
        seq,
    )
    .await?;
    Ok(req.reserved_amount)
}

/// Shared tail of `decide`/`retry_commit`: verify the binding, move the
/// budget into COMMITTED, consume the approval.
async fn approve_with_commit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    po: &PurchaseOrder,
    approval_id: &Uuid,
) -> Result<PoDecideOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let bound_digest = approve_digest(ctx, po);
    let approval = approval::verify_binding(
        tx,
        ctx,
        inv,
        approval_id,
        &bound_digest,
        &ObservedFacts {
            source_version: None,
            beneficiary_revision: None,
        },
    )
    .await
    .map_err(ProcurementError::from)?;

    if po.committed_amount.is_zero() {
        if let Some(budget_id) = po.budget_id {
            // Requisition-sourced POs: free the reservation hold, then
            // commit the actual total — the two holds never coexist in
            // the pipeline.
            let released = release_reservation_for_po(tx, ctx, inv, po, "po_approved").await?;
            let commit_result = budget::commit(
                tx,
                &entity_id,
                &budget_id,
                po.committed_total,
                &po.currency,
                &po.po_id,
                &inv.command_id,
            )
            .await;
            if let Err(e) = commit_result {
                if e.code() == crate::finance::context::error::INSUFFICIENT_RESIDUAL {
                    let budget = rows::get_budget(tx, &entity_id, &budget_id)
                        .await?
                        .ok_or_else(|| ProcurementError::dependency("budget_missing"))?;
                    let wi = shortfall_work_item(tx, ctx, inv, po, &budget_id, &budget.remaining())
                        .await?;
                    let seq = po.event_seq + 1;
                    rows::insert_po_event(
                        tx,
                        &entity_id,
                        &po.po_id,
                        seq,
                        PoEventKind::BudgetDenied,
                        &serde_json::json!({
                            "approval_id": approval_id.to_string(),
                            "budget_id": budget_id.to_string(),
                            "remaining": crate::render::format_money(&budget.remaining()),
                            "reservation_released": crate::render::format_money(&released),
                            "work_item_id": wi.to_string(),
                        }),
                        &inv.command_id,
                        &digest::po_event_identity(&inv.command_id, "budget_denied"),
                    )
                    .await?;
                    let updated = rows::update_po(
                        tx,
                        po,
                        PoLifecycle::Submitted,
                        po.billing_state,
                        po.committed_amount,
                        po.approval_id,
                        po.request_nonce,
                        None,
                        seq,
                    )
                    .await?;
                    return Ok(PoDecideOutcome::Applied {
                        po: Box::new(updated),
                        approval_state: ApprovalState::Approved,
                        budget_denied: Some((e.reason().to_string(), wi)),
                    });
                }
                return Err(e);
            }
        }
    }

    approval::consume_binding(tx, ctx, inv, &approval)
        .await
        .map_err(ProcurementError::from)?;

    let seq = po.event_seq + 1;
    rows::insert_po_event(
        tx,
        &entity_id,
        &po.po_id,
        seq,
        PoEventKind::Approved,
        &serde_json::json!({
            "approval_id": approval_id.to_string(),
            "committed_total": crate::render::format_money(&po.committed_total),
            "budget_id": po.budget_id.map(|b| b.to_string()),
        }),
        &inv.command_id,
        &digest::po_event_identity(&inv.command_id, "approved"),
    )
    .await?;
    let committed = if po.budget_id.is_some() {
        po.committed_total
    } else {
        Decimal::ZERO
    };
    let updated = rows::update_po(
        tx,
        po,
        PoLifecycle::Approved,
        po.billing_state,
        committed,
        po.approval_id,
        po.request_nonce,
        None,
        seq,
    )
    .await?;
    Ok(PoDecideOutcome::Applied {
        po: Box::new(updated),
        approval_state: ApprovalState::Approved,
        budget_denied: None,
    })
}

/// `procurement.po.retry_commit` — a PO parked on a hard-limit
/// shortfall re-executes its still-APPROVED commitment. `bill:draft`.
pub async fn retry_commit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PoRetryCommitSpec,
) -> Result<PoDecideOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let po = rows::get_po_for_update(tx, &entity_id, &spec.po_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", spec.po_id))?;
    if po.lifecycle != PoLifecycle::Submitted || !po.committed_amount.is_zero() {
        return Err(ProcurementError::forbidden(format!(
            "retry_requires_parked:{}",
            po.lifecycle.as_str()
        )));
    }
    let approval_id = po
        .approval_id
        .ok_or_else(|| ProcurementError::dependency("po_approval_missing"))?;
    let seq = po.event_seq + 1;
    rows::insert_po_event(
        tx,
        &entity_id,
        &po.po_id,
        seq,
        PoEventKind::CommitRetried,
        &serde_json::json!({ "approval_id": approval_id.to_string() }),
        &inv.command_id,
        &digest::po_event_identity(&inv.command_id, "commit_retried"),
    )
    .await?;
    let po = rows::update_po(
        tx,
        &po,
        PoLifecycle::Submitted,
        po.billing_state,
        po.committed_amount,
        po.approval_id,
        po.request_nonce,
        None,
        seq,
    )
    .await?;
    approve_with_commit(tx, ctx, inv, &po, &approval_id).await
}

// ---------------------------------------------------------------------------
// cancel — release only outstanding commitments
// ---------------------------------------------------------------------------

pub struct CancelOutcome {
    pub po: PurchaseOrder,
    pub released_amount: Decimal,
}

/// `procurement.po.cancel` — never touches received or billed
/// quantities: cancellation consumes only each line's `outstanding`
/// (`ordered − net_received − cancelled`) and releases exactly that
/// value from the budget's COMMITTED stage. A requisition-sourced PO
/// cancelled pre-approval releases the requisition's RESERVED hold
/// instead (the hold hasn't committed yet).
pub async fn cancel(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PoCancelSpec,
) -> Result<CancelOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let po = rows::get_po_for_update(tx, &entity_id, &spec.po_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", spec.po_id))?;
    if !matches!(
        po.lifecycle,
        PoLifecycle::Draft
            | PoLifecycle::Submitted
            | PoLifecycle::Approved
            | PoLifecycle::PartiallyReceived
    ) {
        return Err(ProcurementError::forbidden(format!(
            "cancel_not_permitted:{}",
            po.lifecycle.as_str()
        )));
    }

    let mut released = Decimal::ZERO;
    let new_lifecycle;

    if matches!(
        po.lifecycle,
        PoLifecycle::Approved | PoLifecycle::PartiallyReceived
    ) {
        // Per-line cancellation of outstanding.
        let lines = rows::list_po_lines_for_update(tx, &po.po_id).await?;
        let mut updated_lines = Vec::with_capacity(lines.len());
        for line in &lines {
            let requested = spec
                .lines
                .iter()
                .find(|s| s.po_line_id == line.po_line_id)
                .map(|s| s.cancel_qty)
                // Empty spec = cancel all outstanding on every line.
                .unwrap_or_else(|| line.outstanding());
            if requested < Decimal::ZERO {
                return Err(ProcurementError::forbidden("cancel_qty_negative"));
            }
            let qty = requested.min(line.outstanding());
            if qty.is_zero() {
                updated_lines.push(line.clone());
                continue;
            }
            let value = crate::finance::context::UnitPrice::new(
                line.unit_price,
                CurrencyCode::parse(&po.currency)
                    .map_err(|_| ProcurementError::dependency("currency_decode"))?,
            )
            .map_err(ProcurementError::from)?
            .extended(&Quantity::new(qty).map_err(ProcurementError::from)?)
            .map_err(ProcurementError::from)?
            .amount
            .amount();
            if let Some(budget_id) = po.budget_id {
                if !po.committed_amount.is_zero() {
                    budget::release(
                        tx,
                        &entity_id,
                        &budget_id,
                        BudgetStage::Committed,
                        value,
                        &po.currency,
                        ("PO_LINE", line.po_line_id.to_string()),
                        format!("release:line:{}:{}", line.po_line_id, inv.command_id),
                        serde_json::json!({
                            "po_id": po.po_id.to_string(),
                            "po_line_id": line.po_line_id.to_string(),
                            "cancel_qty": qty.to_string(),
                            "cause": "po_cancel",
                        }),
                        &inv.command_id,
                    )
                    .await?;
                }
            }
            let updated = rows::apply_po_line_counters(
                tx,
                &line.po_line_id,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                Decimal::ZERO,
                qty,
                None,
                None,
                None,
            )
            .await?;
            released += value;
            updated_lines.push(updated);
        }
        // Terminal resolution: outstanding drained → CANCELLED when
        // nothing was ever received; CLOSED when every net-received
        // quantity is already billed; otherwise the PO stays open
        // awaiting billing (mark_billed closes it).
        let any_outstanding = updated_lines.iter().any(|l| !l.outstanding().is_zero());
        let any_net_received = updated_lines.iter().any(|l| !l.net_received().is_zero());
        let any_unbilled = updated_lines
            .iter()
            .any(|l| l.billed_qty < l.net_received());
        new_lifecycle = if any_outstanding {
            po.lifecycle
        } else if !any_net_received {
            PoLifecycle::Cancelled
        } else if !any_unbilled {
            PoLifecycle::Closed
        } else {
            po.lifecycle
        };
    } else {
        // DRAFT/SUBMITTED: nothing committed; a sourced reservation
        // releases so the budget headroom comes back.
        released = release_reservation_for_po(tx, ctx, inv, &po, "po_cancelled").await?;
        new_lifecycle = PoLifecycle::Cancelled;
    }

    // Revoke a live approval the caller may end.
    if let Some(approval_id) = po.approval_id {
        if let Some(row) = approval::get(tx, &approval_id)
            .await
            .map_err(ProcurementError::from)?
        {
            let live = matches!(
                row.state,
                ApprovalState::Requested | ApprovalState::Approved
            ) && row.consumed_command_id.is_none();
            if live {
                let may = row
                    .requester
                    .get("id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| Uuid::parse_str(s).ok())
                    == Some(ctx.principal().id())
                    || ctx.has_capability(
                        crate::finance::authorization::roles::capability::POLICY_MANAGE,
                    );
                if may {
                    approval::revoke(tx, ctx, inv, &approval_id, Some("po_cancelled"))
                        .await
                        .map_err(ProcurementError::from)?;
                }
            }
        }
    }

    let seq = po.event_seq + 1;
    rows::insert_po_event(
        tx,
        &entity_id,
        &po.po_id,
        seq,
        PoEventKind::Cancelled,
        &serde_json::json!({
            "reason": spec.reason,
            "released_amount": crate::render::format_money(&released),
            "lines": spec.lines.len(),
        }),
        &inv.command_id,
        &digest::po_event_identity(&inv.command_id, "cancelled"),
    )
    .await?;
    let close_cmd = if matches!(new_lifecycle, PoLifecycle::Cancelled | PoLifecycle::Closed) {
        Some(inv.command_id)
    } else {
        None
    };
    // The committed-stage mirror is recomputed as the outstanding value
    // actually held — never a delta that could drift.
    let committed_after = if po.budget_id.is_none() {
        Decimal::ZERO
    } else {
        let lines_now = rows::list_po_lines(tx, &po.po_id).await?;
        lines_now.iter().try_fold(Decimal::ZERO, |acc, l| {
            let v = l
                .outstanding()
                .checked_mul(l.unit_price)
                .ok_or_else(|| ProcurementError::forbidden("committed_recompute_overflow"))?;
            acc.checked_add(v)
                .ok_or_else(|| ProcurementError::forbidden("committed_recompute_overflow"))
        })?
    };
    let updated = rows::update_po(
        tx,
        &po,
        new_lifecycle,
        po.billing_state,
        committed_after,
        po.approval_id,
        po.request_nonce,
        close_cmd,
        seq,
    )
    .await?;
    Ok(CancelOutcome {
        po: updated,
        released_amount: released,
    })
}
