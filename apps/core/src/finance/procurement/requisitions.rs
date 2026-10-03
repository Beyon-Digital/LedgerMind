//! Requisition lifecycle — spend intent → approval-bound reservation.
//!
//! Flow: `create` (DRAFT, lines written whole — drafts are immutable;
//! correct by cancel+recreate) → `submit` (binds the approve intent to
//! a P10 approval, `bill:approve` approver spec with SoD) → `decide`
//! (the approver's APPROVE applies the decision, then attempts the
//! budget reservation: success → APPROVED + hold; hard-limit shortfall
//! → stays SUBMITTED with a required `procurement.budget_shortfall`
//! WorkItem and a recorded `INSUFFICIENT_RESIDUAL` denial — the
//! approval itself stays APPROVED so `retry_reserve` re-executes it
//! when headroom frees) → `convert` (APPROVED → CONVERTED; produces a
//! DRAFT purchase order carrying the reservation handoff) → `cancel`
//! (releases the reservation back to headroom, idempotent on
//! `release:req:{id}`).

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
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
use super::rows;
use super::types::*;

pub const OP_REQ_DECIDE: &str = "procurement.requisition.decide";
const APPROVAL_TTL_SECS: i64 = 7 * 24 * 3600;
const SOURCE_KIND: &str = "proc_requisitions";

/// The intent envelope whose digest the approval binds — the approval
/// gates *this requisition's approval+reservation*. The payload carries
/// the material facts (budget, total, currency); `approval_id = None`.
fn approve_intent_envelope(ctx: &ResolvedExecutionContext, req: &Requisition) -> CommandEnvelope {
    CommandEnvelope {
        command_type: OP_REQ_DECIDE.to_string(),
        contract_version: 1,
        idempotency_key: String::new(),
        entity_id: ctx.entity_id(),
        book_id: req.book_id.or_else(|| ctx.book_id()),
        target: Some(CommandTarget {
            resource_kind: SOURCE_KIND.to_string(),
            resource_id: req.requisition_id.to_string(),
            expected_version: None,
        }),
        payload: serde_json::json!({
            "requisition_id": req.requisition_id.to_string(),
            "budget_id": req.budget_id.map(|b| b.to_string()),
            "estimated_total": crate::render::format_money(&req.estimated_total),
            "currency": req.currency,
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

fn approve_digest(ctx: &ResolvedExecutionContext, req: &Requisition) -> String {
    approve_intent_envelope(ctx, req).payload_digest()
}

/// Raise (or dedupe onto) the required shortfall WorkItem for a parked
/// reservation.
async fn shortfall_work_item(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    req: &Requisition,
    budget_id: &Uuid,
    remaining: &Decimal,
) -> Result<Uuid, ProcurementError> {
    let (item, _deduped) = workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: "procurement.budget_shortfall".to_string(),
            book_id: req.book_id.or_else(|| ctx.book_id()),
            source_kind: Some(SOURCE_KIND.to_string()),
            source_id: Some(req.requisition_id.to_string()),
            source_version: Some(req.row_version),
            title_key: "procurement.requisition.budget_shortfall".to_string(),
            safe_parameters: serde_json::json!({
                "requisition_id": req.requisition_id.to_string(),
                "budget_id": budget_id.to_string(),
                "requested": crate::render::format_money(&req.estimated_total),
                "remaining": crate::render::format_money(remaining),
                "currency": req.currency,
            }),
            reason_code: Some("INSUFFICIENT_RESIDUAL".to_string()),
            priority: 50,
            due_at: None,
            queue: "procurement".to_string(),
            available_actions: serde_json::json!(["retry_reserve", "cancel"]),
            blocked_reasons: serde_json::json!([]),
            evidence_refs: serde_json::json!([]),
            required: true,
            dedupe_key: digest::budget_shortfall_key("requisition", &req.requisition_id),
        },
    )
    .await
    .map_err(ProcurementError::from)?;
    Ok(item.work_item_id)
}

// ---------------------------------------------------------------------------
// create
// ---------------------------------------------------------------------------

pub struct CreateOutcome {
    pub requisition: Requisition,
    pub lines: Vec<RequisitionLine>,
    pub deduplicated: bool,
}

/// `procurement.requisition.create` — a DRAFT requisition, lines whole.
/// Validates the budget binding (exists, ACTIVE, same currency) up
/// front so a doomed reservation can't be drafted.
pub async fn create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RequisitionCreateSpec,
) -> Result<CreateOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    if spec.lines.is_empty() {
        return Err(ProcurementError::forbidden("lines_required"));
    }
    let currency = CurrencyCode::parse(&spec.currency).map_err(ProcurementError::from)?;

    // Budget binding (optional — an unbudgeted requisition is tracked
    // but reserves nothing).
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

    // estimated_total = Σ line extended amounts under the locked
    // rounding policy.
    let mut total = Decimal::ZERO;
    let requisition_id = digest::requisition_identity(&inv.command_id);
    let mut lines = Vec::with_capacity(spec.lines.len());
    for (i, l) in spec.lines.iter().enumerate() {
        let seq = (i + 1) as i32;
        let line_kind = LineKind::parse(&l.line_kind)
            .ok_or_else(|| ProcurementError::forbidden("line_kind_invalid"))?;
        if l.description.trim().is_empty() || l.description.len() > 512 {
            return Err(ProcurementError::forbidden("description_invalid"));
        }
        let qty = Quantity::new(l.quantity).map_err(ProcurementError::from)?;
        let price =
            UnitPrice::new(l.estimated_unit_price, currency).map_err(ProcurementError::from)?;
        let ext = price.extended(&qty).map_err(ProcurementError::from)?;
        total = total
            .checked_add(ext.amount.amount())
            .ok_or_else(|| ProcurementError::forbidden("total_overflow"))?;
        lines.push(RequisitionLine {
            requisition_line_id: digest::requisition_line_identity(&requisition_id, seq),
            entity_id,
            requisition_id,
            seq,
            line_kind,
            description: l.description.trim().to_string(),
            catalog_item_id: l.catalog_item_id,
            uom_code: l.uom_code.clone(),
            quantity: l.quantity,
            estimated_unit_price: l.estimated_unit_price,
            account_id: l.account_id,
            dimension_set_id: l.dimension_set_id,
        });
    }

    let principal = ctx.principal();
    let req = Requisition {
        requisition_id,
        entity_id,
        book_id: spec.book_id.or_else(|| ctx.book_id()),
        budget_id: spec.budget_id,
        party_id: spec.party_id,
        requester_id: principal.id(),
        requester_kind: principal.kind_str().to_string(),
        currency: currency.as_str().to_string(),
        estimated_total: total,
        needed_by: spec.needed_by,
        justification: spec.justification.clone(),
        lifecycle: RequisitionLifecycle::Draft,
        approval_id: None,
        request_nonce: 1,
        reserved_amount: Decimal::ZERO,
        converted_po_id: None,
        event_seq: 1,
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    let deduplicated = rows::get_requisition(tx, &entity_id, &requisition_id)
        .await?
        .is_some();
    let inserted = rows::insert_requisition(tx, &req).await?;
    for line in &lines {
        rows::insert_requisition_line(tx, line).await?;
    }
    if !deduplicated {
        rows::insert_requisition_event(
            tx,
            &entity_id,
            &requisition_id,
            1,
            RequisitionEventKind::Created,
            &serde_json::json!({
                "estimated_total": crate::render::format_money(&total),
                "currency": currency.as_str(),
                "line_count": lines.len(),
                "budget_id": spec.budget_id.map(|b| b.to_string()),
            }),
            &inv.command_id,
            &digest::requisition_event_identity(&inv.command_id, "created"),
        )
        .await?;
    }
    Ok(CreateOutcome {
        requisition: inserted,
        lines,
        deduplicated,
    })
}

// ---------------------------------------------------------------------------
// submit — bind the approve intent into an approval request
// ---------------------------------------------------------------------------

pub struct SubmitOutcome {
    pub requisition: Requisition,
    pub approval_id: Uuid,
    pub deduplicated: bool,
    pub work_item_id: Option<Uuid>,
}

/// `procurement.requisition.submit` — DRAFT (or REJECTED re-request)
/// → SUBMITTED with a bound P10 approval. `bill:draft`.
pub async fn submit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RequisitionSubmitSpec,
) -> Result<SubmitOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let req = rows::get_requisition_for_update(tx, &entity_id, &spec.requisition_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_requisitions", spec.requisition_id))?;

    let re_request = matches!(req.lifecycle, RequisitionLifecycle::Rejected);
    if req.lifecycle != RequisitionLifecycle::Draft && !re_request {
        return Err(ProcurementError::forbidden(format!(
            "submit_requires_draft:{}",
            req.lifecycle.as_str()
        )));
    }

    let bound_digest = approve_digest(ctx, &req);
    let prior_terminal = match req.approval_id {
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
        req.request_nonce + 1
    } else {
        req.request_nonce
    };

    let out = approval::request(
        tx,
        ctx,
        &NewApproval {
            operation: OP_REQ_DECIDE.to_string(),
            contract_version: 1,
            bound_digest,
            source_kind: Some(SOURCE_KIND.to_string()),
            source_id: Some(req.requisition_id.to_string()),
            // The payload material is immutable post-create — the digest
            // is the binding; no version pin.
            source_version: None,
            amount: Some(crate::render::format_money(&req.estimated_total)),
            currency: Some(req.currency.clone()),
            beneficiary_id: req.party_id,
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
                "requisition_id": req.requisition_id.to_string(),
                "budget_id": req.budget_id.map(|b| b.to_string()),
                "estimated_total": crate::render::format_money(&req.estimated_total),
                "currency": req.currency,
            }),
            proposal_ref: None,
            request_nonce,
            create_work_item: true,
            book_id: req.book_id.or_else(|| ctx.book_id()),
        },
    )
    .await
    .map_err(ProcurementError::from)?;

    let seq = req.event_seq + 1;
    rows::insert_requisition_event(
        tx,
        &entity_id,
        &req.requisition_id,
        seq,
        RequisitionEventKind::Submitted,
        &serde_json::json!({
            "approval_id": out.approval.approval_id.to_string(),
            "deduplicated": out.deduplicated,
            "request_nonce": request_nonce,
        }),
        &inv.command_id,
        &digest::requisition_event_identity(&inv.command_id, "submitted"),
    )
    .await?;

    let updated = rows::update_requisition(
        tx,
        &req,
        RequisitionLifecycle::Submitted,
        Some(out.approval.approval_id),
        request_nonce,
        req.reserved_amount,
        req.converted_po_id,
        seq,
    )
    .await?;

    Ok(SubmitOutcome {
        requisition: updated,
        approval_id: out.approval.approval_id,
        deduplicated: out.deduplicated,
        work_item_id: out.work_item_id,
    })
}

// ---------------------------------------------------------------------------
// decide — approve (reserve) / reject
// ---------------------------------------------------------------------------

pub enum ReqDecideOutcome {
    /// The decision applied and (for APPROVE) the reservation landed —
    /// or the reservation shortfell and the requisition parks.
    Applied {
        requisition: Box<Requisition>,
        approval_state: ApprovalState,
        /// Set when APPROVE hit a hard-limit shortfall: the recorded
        /// denial reason + the parked WorkItem.
        budget_denied: Option<(String, Uuid)>,
    },
    /// The approval had already expired — the expiry mark commits; the
    /// caller records a DENIED outcome.
    Expired,
}

/// `procurement.requisition.decide` — the approver's decision.
/// APPROVE applies the decision then attempts the reservation in the
/// same tx (hard-limit shortfall parks instead of spending).
/// `bill:approve` + SoD.
pub async fn decide(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RequisitionDecideSpec,
) -> Result<ReqDecideOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let req = rows::get_requisition_for_update(tx, &entity_id, &spec.requisition_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_requisitions", spec.requisition_id))?;
    if req.lifecycle != RequisitionLifecycle::Submitted {
        return Err(ProcurementError::forbidden(format!(
            "decide_requires_submitted:{}",
            req.lifecycle.as_str()
        )));
    }
    let approval_id = req
        .approval_id
        .ok_or_else(|| ProcurementError::dependency("requisition_approval_missing"))?;
    let decision = ApprovalStepDecision::parse(&spec.decision)
        .ok_or_else(|| ProcurementError::forbidden("decision_invalid"))?;

    let out = approval::decide(tx, ctx, inv, &approval_id, decision, spec.reason.as_deref())
        .await
        .map_err(ProcurementError::from)?;

    let approval::DecideOutcome::Applied(approval_row) = out else {
        return Ok(ReqDecideOutcome::Expired);
    };

    match approval_row.state {
        ApprovalState::Rejected => {
            let seq = req.event_seq + 1;
            rows::insert_requisition_event(
                tx,
                &entity_id,
                &req.requisition_id,
                seq,
                RequisitionEventKind::Rejected,
                &serde_json::json!({
                    "approval_id": approval_id.to_string(),
                    "reason": spec.reason,
                }),
                &inv.command_id,
                &digest::requisition_event_identity(&inv.command_id, "decided"),
            )
            .await?;
            let updated = rows::update_requisition(
                tx,
                &req,
                RequisitionLifecycle::Rejected,
                req.approval_id,
                req.request_nonce,
                req.reserved_amount,
                req.converted_po_id,
                seq,
            )
            .await?;
            Ok(ReqDecideOutcome::Applied {
                requisition: Box::new(updated),
                approval_state: ApprovalState::Rejected,
                budget_denied: None,
            })
        }
        ApprovalState::Requested => {
            // Quorum not yet met — record the step, stay SUBMITTED.
            let seq = req.event_seq + 1;
            rows::insert_requisition_event(
                tx,
                &entity_id,
                &req.requisition_id,
                seq,
                RequisitionEventKind::Submitted,
                &serde_json::json!({
                    "approval_id": approval_id.to_string(),
                    "decision": spec.decision,
                    "approval_state": "REQUESTED",
                }),
                &inv.command_id,
                &digest::requisition_event_identity(&inv.command_id, "decided"),
            )
            .await?;
            let updated = rows::update_requisition(
                tx,
                &req,
                RequisitionLifecycle::Submitted,
                req.approval_id,
                req.request_nonce,
                req.reserved_amount,
                req.converted_po_id,
                seq,
            )
            .await?;
            Ok(ReqDecideOutcome::Applied {
                requisition: Box::new(updated),
                approval_state: ApprovalState::Requested,
                budget_denied: None,
            })
        }
        ApprovalState::Approved => approve_with_reservation(tx, ctx, inv, &req, &approval_id).await,
        other => Err(ProcurementError::dependency(format!(
            "decide_state_unexpected:{}",
            other.as_str()
        ))),
    }
}

/// Shared tail of `decide`/`retry_reserve`: verify the bound intent,
/// attempt the reservation, consume the approval on success.
async fn approve_with_reservation(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    req: &Requisition,
    approval_id: &Uuid,
) -> Result<ReqDecideOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let bound_digest = approve_digest(ctx, req);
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

    // The reservation attempt — budget row FOR UPDATE serializes racing
    // approvals; a hard shortfall parks the (approved) requisition.
    if let Some(budget_id) = req.budget_id {
        if req.reserved_amount.is_zero() {
            match budget::reserve(
                tx,
                &entity_id,
                &budget_id,
                req.estimated_total,
                &req.currency,
                &req.requisition_id,
                &inv.command_id,
            )
            .await
            {
                Ok(_) => {}
                Err(e) if e.code() == crate::finance::context::error::INSUFFICIENT_RESIDUAL => {
                    let budget = rows::get_budget(tx, &entity_id, &budget_id)
                        .await?
                        .ok_or_else(|| ProcurementError::dependency("budget_missing"))?;
                    let wi =
                        shortfall_work_item(tx, ctx, inv, req, &budget_id, &budget.remaining())
                            .await?;
                    let seq = req.event_seq + 1;
                    rows::insert_requisition_event(
                        tx,
                        &entity_id,
                        &req.requisition_id,
                        seq,
                        RequisitionEventKind::BudgetDenied,
                        &serde_json::json!({
                            "approval_id": approval_id.to_string(),
                            "budget_id": budget_id.to_string(),
                            "remaining": crate::render::format_money(&budget.remaining()),
                            "work_item_id": wi.to_string(),
                        }),
                        &inv.command_id,
                        &digest::requisition_event_identity(&inv.command_id, "budget_denied"),
                    )
                    .await?;
                    // The approval stays APPROVED-but-unconsumed — the
                    // requisition parks SUBMITTED for retry_reserve.
                    // The row's event_seq still advances to cover the
                    // BUDGET_DENIED event above.
                    let updated = rows::update_requisition(
                        tx,
                        req,
                        RequisitionLifecycle::Submitted,
                        req.approval_id,
                        req.request_nonce,
                        req.reserved_amount,
                        req.converted_po_id,
                        seq,
                    )
                    .await?;
                    return Ok(ReqDecideOutcome::Applied {
                        requisition: Box::new(updated),
                        approval_state: ApprovalState::Approved,
                        budget_denied: Some((e.reason().to_string(), wi)),
                    });
                }
                Err(e) => return Err(e),
            }
        }
    }

    approval::consume_binding(tx, ctx, inv, &approval)
        .await
        .map_err(ProcurementError::from)?;

    let seq = req.event_seq + 1;
    rows::insert_requisition_event(
        tx,
        &entity_id,
        &req.requisition_id,
        seq,
        RequisitionEventKind::Approved,
        &serde_json::json!({
            "approval_id": approval_id.to_string(),
            "reserved_amount": crate::render::format_money(&req.estimated_total),
        }),
        &inv.command_id,
        &digest::requisition_event_identity(&inv.command_id, "approved"),
    )
    .await?;
    let reserved = if req.budget_id.is_some() {
        req.estimated_total
    } else {
        Decimal::ZERO
    };
    let updated = rows::update_requisition(
        tx,
        req,
        RequisitionLifecycle::Approved,
        req.approval_id,
        req.request_nonce,
        reserved,
        req.converted_po_id,
        seq,
    )
    .await?;
    Ok(ReqDecideOutcome::Applied {
        requisition: Box::new(updated),
        approval_state: ApprovalState::Approved,
        budget_denied: None,
    })
}

// ---------------------------------------------------------------------------
// retry_reserve — re-execute a parked (approved) reservation
// ---------------------------------------------------------------------------

/// `procurement.requisition.retry_reserve` — a requisition parked on a
/// hard-limit shortfall re-attempts its reservation under the same
/// still-APPROVED approval. `bill:draft` (the requester side).
pub async fn retry_reserve(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RequisitionRetrySpec,
) -> Result<ReqDecideOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let req = rows::get_requisition_for_update(tx, &entity_id, &spec.requisition_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_requisitions", spec.requisition_id))?;
    if req.lifecycle != RequisitionLifecycle::Submitted || !req.reserved_amount.is_zero() {
        return Err(ProcurementError::forbidden(format!(
            "retry_requires_parked:{}",
            req.lifecycle.as_str()
        )));
    }
    let approval_id = req
        .approval_id
        .ok_or_else(|| ProcurementError::dependency("requisition_approval_missing"))?;
    let seq = req.event_seq + 1;
    rows::insert_requisition_event(
        tx,
        &entity_id,
        &req.requisition_id,
        seq,
        RequisitionEventKind::ReserveRetried,
        &serde_json::json!({ "approval_id": approval_id.to_string() }),
        &inv.command_id,
        &digest::requisition_event_identity(&inv.command_id, "reserve_retried"),
    )
    .await?;
    let req = rows::update_requisition(
        tx,
        &req,
        RequisitionLifecycle::Submitted,
        req.approval_id,
        req.request_nonce,
        req.reserved_amount,
        req.converted_po_id,
        seq,
    )
    .await?;
    approve_with_reservation(tx, ctx, inv, &req, &approval_id).await
}

// ---------------------------------------------------------------------------
// cancel
// ---------------------------------------------------------------------------

pub struct CancelOutcome {
    pub requisition: Requisition,
    /// The budget event releasing the reservation (when one existed).
    pub released_amount: Decimal,
    pub release_deduplicated: bool,
}

/// `procurement.requisition.cancel` — releases any held reservation;
/// live approvals are revoked when the caller may (`requester` or
/// `policy:manage`), otherwise the TTL sweep ends them.
pub async fn cancel(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RequisitionCancelSpec,
) -> Result<CancelOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let req = rows::get_requisition_for_update(tx, &entity_id, &spec.requisition_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_requisitions", spec.requisition_id))?;
    if !matches!(
        req.lifecycle,
        RequisitionLifecycle::Draft
            | RequisitionLifecycle::Submitted
            | RequisitionLifecycle::Approved
    ) {
        return Err(ProcurementError::forbidden(format!(
            "cancel_not_permitted:{}",
            req.lifecycle.as_str()
        )));
    }

    let mut released = Decimal::ZERO;
    let mut deduped = false;
    if !req.reserved_amount.is_zero() {
        let budget_id = req
            .budget_id
            .ok_or_else(|| ProcurementError::dependency("budget_link_missing"))?;
        let out = budget::release(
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
                "cause": "cancel",
            }),
            &inv.command_id,
        )
        .await?;
        released = req.reserved_amount;
        deduped = out.deduplicated;
    }

    // Revoke a live approval the caller owns — the parked/requested
    // authority must not linger usable.
    if let Some(approval_id) = req.approval_id {
        if let Some(row) = approval::get(tx, &approval_id)
            .await
            .map_err(ProcurementError::from)?
        {
            let live = matches!(
                row.state,
                ApprovalState::Requested | ApprovalState::Approved
            ) && row.consumed_command_id.is_none();
            let may = row
                .requester
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
                == Some(ctx.principal().id())
                || ctx.has_capability(
                    crate::finance::authorization::roles::capability::POLICY_MANAGE,
                );
            if live && may {
                approval::revoke(tx, ctx, inv, &approval_id, Some("requisition_cancelled"))
                    .await
                    .map_err(ProcurementError::from)?;
            }
        }
    }

    let seq = req.event_seq + 1;
    rows::insert_requisition_event(
        tx,
        &entity_id,
        &req.requisition_id,
        seq,
        RequisitionEventKind::Cancelled,
        &serde_json::json!({
            "reason": spec.reason,
            "released_amount": crate::render::format_money(&released),
            "release_deduplicated": deduped,
        }),
        &inv.command_id,
        &digest::requisition_event_identity(&inv.command_id, "cancelled"),
    )
    .await?;
    let updated = rows::update_requisition(
        tx,
        &req,
        RequisitionLifecycle::Cancelled,
        req.approval_id,
        req.request_nonce,
        Decimal::ZERO,
        req.converted_po_id,
        seq,
    )
    .await?;
    Ok(CancelOutcome {
        requisition: updated,
        released_amount: released,
        release_deduplicated: deduped,
    })
}

// ---------------------------------------------------------------------------
// convert — APPROVED requisition → DRAFT purchase order
// ---------------------------------------------------------------------------

pub struct ConvertOutcome {
    pub requisition: Requisition,
    pub po: PurchaseOrder,
    pub po_lines: Vec<PoLine>,
    pub deduplicated: bool,
}

/// `procurement.requisition.convert` — carries the requisition's
/// reservation handoff into a new DRAFT PO. The reservation stays held
/// until the PO's own approval converts it to a commitment (or the PO's
/// reject/cancel releases it).
pub async fn convert(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RequisitionConvertSpec,
) -> Result<ConvertOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    let req = rows::get_requisition_for_update(tx, &entity_id, &spec.requisition_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_requisitions", spec.requisition_id))?;
    if req.lifecycle != RequisitionLifecycle::Approved {
        return Err(ProcurementError::forbidden(format!(
            "convert_requires_approved:{}",
            req.lifecycle.as_str()
        )));
    }

    // The vendor must carry the VENDOR role.
    let roles = crate::finance::commercial::master_data::parties::live_roles(tx, spec.party_id)
        .await
        .map_err(ProcurementError::from)?;
    if !roles
        .iter()
        .any(|r| r.role == crate::finance::commercial::master_data::types::PartyRoleKind::Vendor)
    {
        return Err(ProcurementError::forbidden("party_not_vendor"));
    }

    let req_lines = rows::list_requisition_lines(tx, &req.requisition_id).await?;
    if spec.lines.is_empty() {
        return Err(ProcurementError::forbidden("lines_required"));
    }
    // Every requisition line must be carried exactly once.
    let mut covered: Vec<Uuid> = req_lines.iter().map(|l| l.requisition_line_id).collect();
    for l in &spec.lines {
        let rl = l
            .requisition_line_id
            .ok_or_else(|| ProcurementError::forbidden("requisition_line_required"))?;
        let pos = covered.iter().position(|id| *id == rl);
        match pos {
            Some(i) => {
                covered.remove(i);
            }
            None => {
                return Err(ProcurementError::forbidden("requisition_line_mismatch"));
            }
        }
    }
    if !covered.is_empty() {
        return Err(ProcurementError::forbidden("requisition_lines_uncovered"));
    }

    let po_id = digest::po_identity(&inv.command_id);
    let deduplicated = rows::get_po(tx, &entity_id, &po_id).await?.is_some();
    let currency = CurrencyCode::parse(&req.currency)
        .map_err(|_| ProcurementError::dependency("req_currency_decode"))?;

    let mut committed_total = Decimal::ZERO;
    let mut po_lines = Vec::with_capacity(spec.lines.len());
    for (i, l) in spec.lines.iter().enumerate() {
        let seq = (i + 1) as i32;
        let line_kind = LineKind::parse(&l.line_kind)
            .ok_or_else(|| ProcurementError::forbidden("line_kind_invalid"))?;
        let qty = Quantity::new(l.ordered_qty).map_err(ProcurementError::from)?;
        let price = UnitPrice::new(l.unit_price, currency).map_err(ProcurementError::from)?;
        let ext = price.extended(&qty).map_err(ProcurementError::from)?;
        committed_total = committed_total
            .checked_add(ext.amount.amount())
            .ok_or_else(|| ProcurementError::forbidden("total_overflow"))?;
        let ceiling = ceiling_for(l.ordered_qty, l.over_tolerance_pct)?;
        po_lines.push(PoLine {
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

    if !deduplicated {
        let po = PurchaseOrder {
            po_id,
            entity_id,
            book_id: req.book_id,
            requisition_id: Some(req.requisition_id),
            party_id: spec.party_id,
            budget_id: req.budget_id,
            po_ref: None,
            po_ref_norm: None,
            currency: req.currency.clone(),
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
        for line in &po_lines {
            rows::insert_po_line(tx, line).await?;
        }
        rows::insert_po_event(
            tx,
            &entity_id,
            &po_id,
            1,
            PoEventKind::Created,
            &serde_json::json!({
                "requisition_id": req.requisition_id.to_string(),
                "party_id": spec.party_id.to_string(),
                "committed_total": crate::render::format_money(&committed_total),
                "currency": req.currency,
            }),
            &inv.command_id,
            &digest::po_event_identity(&inv.command_id, "created"),
        )
        .await?;

        let seq = req.event_seq + 1;
        rows::insert_requisition_event(
            tx,
            &entity_id,
            &req.requisition_id,
            seq,
            RequisitionEventKind::Converted,
            &serde_json::json!({
                "po_id": po_id.to_string(),
                "committed_total": crate::render::format_money(&committed_total),
            }),
            &inv.command_id,
            &digest::requisition_event_identity(&inv.command_id, "converted"),
        )
        .await?;
        let updated = rows::update_requisition(
            tx,
            &req,
            RequisitionLifecycle::Converted,
            req.approval_id,
            req.request_nonce,
            req.reserved_amount,
            Some(po_id),
            seq,
        )
        .await?;
        Ok(ConvertOutcome {
            requisition: updated,
            po,
            po_lines,
            deduplicated: false,
        })
    } else {
        let po = rows::get_po(tx, &entity_id, &po_id)
            .await?
            .ok_or_else(|| ProcurementError::dependency("po_converge"))?;
        let po_lines = rows::list_po_lines(tx, &po_id).await?;
        let req_now = rows::get_requisition(tx, &entity_id, &req.requisition_id)
            .await?
            .ok_or_else(|| ProcurementError::dependency("requisition_converge"))?;
        Ok(ConvertOutcome {
            requisition: req_now,
            po,
            po_lines,
            deduplicated: true,
        })
    }
}

/// `ordered × (1 + pct/100)` — the receivable ceiling a line was
/// ordered under. Uses the same half-even rounding at scale 8.
pub(crate) fn ceiling_for(
    ordered_qty: Decimal,
    over_tolerance_pct: Decimal,
) -> Result<Decimal, ProcurementError> {
    if over_tolerance_pct < Decimal::ZERO || over_tolerance_pct >= Decimal::from(1_000_000u32) {
        return Err(ProcurementError::forbidden("over_tolerance_invalid"));
    }
    let exact = ordered_qty
        .checked_add(
            ordered_qty
                .checked_mul(over_tolerance_pct)
                .and_then(|v| v.checked_div(Decimal::from(100u32)))
                .ok_or_else(|| ProcurementError::forbidden("ceiling_overflow"))?,
        )
        .ok_or_else(|| ProcurementError::forbidden("ceiling_overflow"))?;
    Ok(exact.round_dp_with_strategy(8, rust_decimal::RoundingStrategy::MidpointNearestEven))
}
