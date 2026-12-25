//! The command surface of `finance::expenses` — every write is a typed
//! command through `uow::execute` (receipt + effects + audit + outbox in
//! the same tx). `post` and `void` declare `envelope.posting` so the UoW
//! takes period guards in contract order before the handler.
//!
//! Capability mapping (the fixed §8.1 vocabulary — the lane reuses the
//! bill/payment tokens; contract-impact records the rationale):
//! - register / submit / cancel / resolve_duplicate → `bill:draft`
//! - decide → `bill:approve`
//! - post → `bill:post`
//! - void → `journal:adjust`
//! - sync / card.clear → `payment:reconcile`
//! - policy upsert / activate → `policy:manage`

use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::claims;
use super::clearing;
use super::error::ExpenseError;
use super::policy;
use super::types::*;

/// Command-type vocabulary (the `command_type` on receipts).
pub const OP_REGISTER: &str = "expenses.claim.register";
pub const OP_SUBMIT: &str = "expenses.claim.submit";
pub const OP_DECIDE: &str = "expenses.claim.decide";
pub const OP_POST: &str = claims::OP_POST;
pub const OP_CANCEL: &str = "expenses.claim.cancel";
pub const OP_RESOLVE_DUPLICATE: &str = "expenses.claim.resolve_duplicate";
pub const OP_VOID: &str = "expenses.claim.void";
pub const OP_SYNC: &str = "expenses.claim.sync";
pub const OP_CARD_CLEAR: &str = "expenses.card.clear";
pub const OP_POLICY_UPSERT: &str = "expenses.policy.upsert";
pub const OP_POLICY_ACTIVATE: &str = "expenses.policy.activate";

const EFFECT_CLAIM: &str = "EXPENSE_CLAIM";
const EFFECT_OPEN_ITEM: &str = "AP_OPEN_ITEM";
const EFFECT_JOURNAL: &str = "BOOK_JOURNAL";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
const EFFECT_APPROVAL: &str = "APPROVAL";
const EFFECT_POLICY_DECISION: &str = "POLICY_DECISION";
const EFFECT_CLEARING: &str = "EXPENSE_CARD_CLEARING";
const EFFECT_POLICY_PROFILE: &str = "EXPENSE_POLICY_PROFILE";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ExpenseError> {
    if !ctx.has_capability(cap) {
        return Err(ExpenseError::forbidden(format!("capability:{cap}")));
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

fn claim_target(claim_id: &Uuid, version: Option<i64>) -> CommandTarget {
    CommandTarget {
        resource_kind: "expense_claim".to_string(),
        resource_id: claim_id.to_string(),
        expected_version: version,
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

fn money(d: &rust_decimal::Decimal) -> serde_json::Value {
    crate::render::format_money(d).into()
}

fn opt_s(v: Option<String>) -> serde_json::Value {
    v.map(serde_json::Value::String)
        .unwrap_or(serde_json::Value::Null)
}

fn opt_u(v: Option<Uuid>) -> serde_json::Value {
    v.map(|u| u.to_string().into())
        .unwrap_or(serde_json::Value::Null)
}

fn claim_json(claim: &ExpenseClaim) -> serde_json::Value {
    serde_json::json!({
        "claim_id": claim.claim_id.to_string(),
        "employee_party_id": claim.employee_party_id.to_string(),
        "book_id": claim.book_id.to_string(),
        "claim_reference": claim.claim_reference,
        "ref_serial": claim.ref_serial,
        "report_date": claim.report_date.to_db_string(),
        "currency": claim.currency,
        "card_party_id": opt_u(claim.card_party_id),
        "beneficiary_id": opt_u(claim.beneficiary_id),
        "beneficiary_revision": claim.beneficiary_revision,
        "line_count": claim.line_count,
        "personal_total": money(&claim.personal_total),
        "card_total": money(&claim.card_total),
        "mileage_total": money(&claim.mileage_total),
        "policy_set_name": opt_s(claim.policy_set_name.clone()),
        "policy_decision_id": opt_u(claim.policy_decision_id),
        "policy_outcome": opt_s(claim.policy_outcome.clone()),
        "policy_revision": opt_s(claim.policy_revision.clone()),
        "lifecycle": claim.lifecycle.as_str(),
        "duplicate_state": claim.duplicate_state.as_str(),
        "duplicate_of_claim_id": opt_u(claim.duplicate_of_claim_id),
        "duplicate_work_item_id": opt_u(claim.duplicate_work_item_id),
        "approval_id": opt_u(claim.approval_id),
        "planned_accounting_date": claim.planned_accounting_date.map(|d| d.to_db_string()),
        "employee_header_id": opt_u(claim.employee_header_id),
        "card_header_id": opt_u(claim.card_header_id),
        "employee_document_number": opt_s(claim.employee_document_number.clone()),
        "card_document_number": opt_s(claim.card_document_number.clone()),
        "employee_open_item_id": opt_u(claim.employee_open_item_id),
        "card_open_item_id": opt_u(claim.card_open_item_id),
        "reimbursed_total": money(&claim.reimbursed_total),
        "reimbursement_state": claim.reimbursement_state.as_str(),
        "row_version": claim.row_version,
    })
}

/// `expenses/preview_claim_line`: what a claim's line would claim and send to
/// cost. `bill:draft`, as registering it needs.
pub async fn preview_claim_line(
    tx: &sea_orm::DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    spec: &LinePreviewSpec,
) -> Result<serde_json::Value, ExpenseError> {
    require(ctx, capability::BILL_DRAFT)?;
    claims::preview_line(tx, ctx, spec).await
}

// ---------------------------------------------------------------------------
// register — intake the report
// ---------------------------------------------------------------------------

/// `expenses.claim.register` — intake an employee expense report with
/// its lines and media-linked receipts; dedupes identical registrations,
/// parks same-employee+ref collisions as a required WorkItem, flags
/// receipt collisions / near-duplicates SUSPECT behind a review
/// WorkItem. `bill:draft`.
pub async fn register_claim(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RegisterSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_REGISTER,
        idempotency_key,
        serde_json::json!({
            "employee_party_id": spec.employee_party_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "claim_reference": spec.claim_reference,
            "report_date": spec.report_date.to_db_string(),
            "currency": spec.currency,
            "card_party_id": spec.card_party_id.map(|p| p.to_string()),
            "beneficiary_id": spec.beneficiary_id.map(|b| b.to_string()),
            "received_channel": spec.received_channel,
            "memo": spec.memo,
            "lines": spec.lines.iter().map(|l| {
                let mut line = serde_json::json!({
                    "description": l.description,
                    "expense_date": l.expense_date.to_db_string(),
                    "category": l.category,
                    "paid_by": l.paid_by.as_str(),
                    "amount": l.amount,
                    "quantity": l.quantity,
                    "rate_kind": l.rate_kind.map(|k| k.as_str()),
                    "account_id": l.account_id.map(|a| a.to_string()),
                    "tax_code": l.tax_code,
                });
                l.purchase.insert_into(&mut line);
                if let Some(invoice) = &l.supplier_invoice {
                    line["supplier_invoice"] = serde_json::json!(invoice);
                }
                line
            }).collect::<Vec<_>>(),
            "receipts": spec.receipts.iter().map(|r| serde_json::json!({
                "line_ordinal": r.line_ordinal,
                "evidence_id": r.evidence_id.map(|e| e.to_string()),
                "media_object_id": r.media_object_id.map(|m| m.to_string()),
                "checksum_sha256": r.checksum_sha256,
                "receipt_number": r.receipt_number,
                "issued_date": r.issued_date.map(|d| d.to_db_string()),
                "amount": r.amount,
            })).collect::<Vec<_>>(),
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = claims::register(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            let mut bids = Vec::new();
            let mut effects = Vec::new();
            if let Some(claim) = &outcome.claim {
                bids.push(bid("expense_claims", claim.claim_id));
                effects.push(effect(
                    EFFECT_CLAIM,
                    "claim:0".into(),
                    Some(claim.book_id),
                    Some(claim.claim_id.to_string()),
                ));
            }
            if let Some(wi) = outcome.work_item_id {
                bids.push(bid("work_items", wi));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    Some(spec.book_id),
                    Some(wi.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "claim": outcome.claim.as_ref().map(claim_json),
                    "created": outcome.created,
                    "duplicate_of_claim_id": opt_u(outcome.duplicate_of_claim_id),
                    "ref_conflict": outcome.ref_conflict,
                    "work_item_id": opt_u(outcome.work_item_id),
                    "suspect_of_claim_ids": outcome.suspect_of_claim_ids
                        .iter()
                        .map(|u| u.to_string())
                        .collect::<Vec<_>>(),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ExpenseError::from)
}

// ---------------------------------------------------------------------------
// submit — policy eval + drafts + bound approval
// ---------------------------------------------------------------------------

/// `expenses.claim.submit` — evaluates the named P10 policy set over the
/// claim facts, builds the bound BILL drafts, and requests the bound
/// approval. A DENY verdict commits as a recorded denial (decision row +
/// claim policy stamps persist as evidence; the claim stays DRAFT).
/// `bill:draft`.
pub async fn submit_claim(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SubmitSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_SUBMIT,
        idempotency_key,
        serde_json::json!({
            "claim_id": spec.claim_id.to_string(),
            "policy_set_name": spec.policy_set_name,
            "accounting_date": spec.accounting_date.to_db_string(),
        }),
        Some(claim_target(&spec.claim_id, None)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = claims::submit(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            match outcome {
                claims::SubmitOutcome::Submitted {
                    claim,
                    approval_id,
                    deduplicated,
                    work_item_id,
                    policy_decision_id,
                    policy_outcome,
                } => {
                    let mut bids = vec![
                        bid("expense_claims", claim.claim_id),
                        bid("approvals", approval_id),
                        bid("policy_decisions", policy_decision_id),
                    ];
                    let mut effects = vec![
                        effect(
                            EFFECT_CLAIM,
                            "claim:0".into(),
                            Some(claim.book_id),
                            Some(claim.claim_id.to_string()),
                        ),
                        effect(
                            EFFECT_APPROVAL,
                            "approval:0".into(),
                            Some(claim.book_id),
                            Some(approval_id.to_string()),
                        ),
                        effect(
                            EFFECT_POLICY_DECISION,
                            "policy-decision:0".into(),
                            Some(claim.book_id),
                            Some(policy_decision_id.to_string()),
                        ),
                    ];
                    if let Some(wi) = work_item_id {
                        bids.push(bid("work_items", wi));
                        effects.push(effect(
                            EFFECT_WORK_ITEM,
                            "work-item:0".into(),
                            Some(claim.book_id),
                            Some(wi.to_string()),
                        ));
                    }
                    Ok(uow::succeeded(
                        serde_json::json!({
                            "claim": claim_json(&claim),
                            "approval_id": approval_id.to_string(),
                            "deduplicated": deduplicated,
                            "work_item_id": opt_u(work_item_id),
                            "policy_decision_id": policy_decision_id.to_string(),
                            "policy_outcome": policy_outcome,
                        }),
                        bids,
                        effects,
                    ))
                }
                // The decision row + claim policy stamps commit as
                // evidence under the recorded denial.
                claims::SubmitOutcome::PolicyDenied {
                    claim,
                    policy_decision_id,
                    policy_revision,
                } => Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "policy_denied",
                    "the expense policy set denied this claim's post intent",
                    serde_json::json!({
                        "claim": claim_json(&claim),
                        "policy_decision_id": policy_decision_id.to_string(),
                        "policy_revision": opt_s(policy_revision),
                    }),
                )),
            }
        })
    })
    .await
    .map_err(ExpenseError::from)
}

// ---------------------------------------------------------------------------
// decide — the approver's typed decision
// ---------------------------------------------------------------------------

/// `expenses.claim.decide` — the bound approval's typed decision;
/// moves the claim APPROVED/REJECTED. `bill:approve`.
pub async fn decide_claim(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DecideSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_DECIDE,
        idempotency_key,
        serde_json::json!({
            "claim_id": spec.claim_id.to_string(),
            "decision": spec.decision,
            "reason": spec.reason,
        }),
        Some(claim_target(&spec.claim_id, None)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = claims::decide(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            match outcome {
                claims::DecideOutcome::Applied {
                    claim,
                    approval_state,
                } => Ok(uow::succeeded(
                    serde_json::json!({
                        "claim": claim_json(&claim),
                        "approval_state": approval_state.as_str(),
                    }),
                    vec![bid("expense_claims", claim.claim_id)],
                    vec![effect(
                        EFFECT_CLAIM,
                        "claim:0".into(),
                        Some(claim.book_id),
                        Some(claim.claim_id.to_string()),
                    )],
                )),
                // The expiry mark is written inside decide — the DENIED
                // receipt records it so both commit together.
                claims::DecideOutcome::Expired => Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "approval_expired",
                    "the approval request expired before the decision landed",
                    serde_json::json!({ "approval_state": "EXPIRED" }),
                )),
            }
        })
    })
    .await
    .map_err(ExpenseError::from)
}

// ---------------------------------------------------------------------------
// post — issue the bound drafts; open items materialize via the hook
// ---------------------------------------------------------------------------

/// `expenses.claim.post` — verifies the bound approval (digest +
/// draft version + beneficiary pin), issues the employee (and
/// corporate-card) BILL draft(s), and lands the `ap_open_items`
/// payable(s) + card clearing in one commit. `bill:post`.
pub async fn post_claim(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PostSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::BILL_POST)?;
    // The envelope's digest is exactly the digest the approval bound —
    // `post_intent_envelope` builds the canonical post material from the
    // spec alone.
    let mut env = claims::post_intent_envelope(
        ctx,
        &spec.claim_id,
        &spec.book_id,
        &spec.accounting_date,
        spec.expected_version,
    );
    env.idempotency_key = idempotency_key.to_string();
    env.correlation_id = ctx.correlation_id().map(str::to_string);
    env.causation_id = ctx.causation_id().map(str::to_string);
    env.posting = Some(PostingScope {
        accounting_date: spec.accounting_date,
        book_ids: vec![spec.book_id],
    });
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = claims::post(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            let mut bids = vec![bid("expense_claims", outcome.claim.claim_id)];
            let mut effects = vec![effect(
                EFFECT_CLAIM,
                "claim:0".into(),
                Some(spec.book_id),
                Some(outcome.claim.claim_id.to_string()),
            )];
            if let (Some(item), Some(journal)) =
                (outcome.employee_open_item_id, outcome.employee_journal_id)
            {
                bids.push(bid("ap_open_items", item));
                bids.push(bid("book_journals", journal));
                effects.push(effect(
                    EFFECT_OPEN_ITEM,
                    "open-item:0".into(),
                    Some(spec.book_id),
                    Some(item.to_string()),
                ));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "journal:0".into(),
                    Some(spec.book_id),
                    Some(journal.to_string()),
                ));
            }
            if let (Some(item), Some(journal)) =
                (outcome.card_open_item_id, outcome.card_journal_id)
            {
                bids.push(bid("ap_open_items", item));
                bids.push(bid("book_journals", journal));
                effects.push(effect(
                    EFFECT_OPEN_ITEM,
                    "open-item:1".into(),
                    Some(spec.book_id),
                    Some(item.to_string()),
                ));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "journal:1".into(),
                    Some(spec.book_id),
                    Some(journal.to_string()),
                ));
            }
            if let Some(clearing_id) = outcome.clearing_id {
                bids.push(bid("expense_card_clearings", clearing_id));
                effects.push(effect(
                    EFFECT_CLEARING,
                    "clearing:0".into(),
                    Some(spec.book_id),
                    Some(clearing_id.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "claim": claim_json(&outcome.claim),
                    "employee_open_item_id": opt_u(outcome.employee_open_item_id),
                    "card_open_item_id": opt_u(outcome.card_open_item_id),
                    "employee_document_number": opt_s(outcome.employee_document_number),
                    "card_document_number": opt_s(outcome.card_document_number),
                    "employee_journal_id": opt_u(outcome.employee_journal_id),
                    "card_journal_id": opt_u(outcome.card_journal_id),
                    "clearing_id": opt_u(outcome.clearing_id),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ExpenseError::from)
}

// ---------------------------------------------------------------------------
// cancel / resolve_duplicate / void / sync / card clear
// ---------------------------------------------------------------------------

/// `expenses.claim.cancel` — withdraws a claim before posting; revokes
/// the live approval when the canceller is the requester. `bill:draft`.
pub async fn cancel_claim(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CancelSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_CANCEL,
        idempotency_key,
        serde_json::json!({
            "claim_id": spec.claim_id.to_string(),
            "reason": spec.reason,
        }),
        Some(claim_target(&spec.claim_id, None)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let claim = claims::cancel(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "claim": claim_json(&claim) }),
                vec![bid("expense_claims", claim.claim_id)],
                vec![effect(
                    EFFECT_CLAIM,
                    "claim:0".into(),
                    Some(claim.book_id),
                    Some(claim.claim_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ExpenseError::from)
}

/// `expenses.claim.resolve_duplicate` — the reviewer's verdict on the
/// flagged duplicate axis. `bill:draft`.
pub async fn resolve_duplicate_claim(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ResolveDuplicateSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_RESOLVE_DUPLICATE,
        idempotency_key,
        serde_json::json!({
            "claim_id": spec.claim_id.to_string(),
            "resolution": spec.resolution,
            "reason": spec.reason,
        }),
        Some(claim_target(&spec.claim_id, None)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let claim = claims::resolve_duplicate(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "claim": claim_json(&claim) }),
                vec![bid("expense_claims", claim.claim_id)],
                vec![effect(
                    EFFECT_CLAIM,
                    "claim:0".into(),
                    Some(claim.book_id),
                    Some(claim.claim_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ExpenseError::from)
}

/// `expenses.claim.void` — the correction lifecycle for a posted claim:
/// voids the issued documents (mirrored reversal journals post in-tx)
/// and absorbs the open items via `payables::close` (VOID_ABSORB); the
/// card clearing absorbs too. Requires both payables fully unsettled.
/// `journal:adjust`.
pub async fn void_claim(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: VoidSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_VOID,
        idempotency_key,
        serde_json::json!({
            "claim_id": spec.claim_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "reason": spec.reason,
            "accounting_date": spec.accounting_date.to_db_string(),
        }),
        Some(claim_target(&spec.claim_id, None)),
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = claims::void(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            let mut bids = vec![bid("expense_claims", outcome.claim.claim_id)];
            let mut effects = vec![effect(
                EFFECT_CLAIM,
                "claim:0".into(),
                Some(outcome.claim.book_id),
                Some(outcome.claim.claim_id.to_string()),
            )];
            if let Some(j) = outcome.employee_void_journal_id {
                bids.push(bid("book_journals", j));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "void-journal:0".into(),
                    Some(outcome.claim.book_id),
                    Some(j.to_string()),
                ));
            }
            if let Some(j) = outcome.card_void_journal_id {
                bids.push(bid("book_journals", j));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "void-journal:1".into(),
                    Some(outcome.claim.book_id),
                    Some(j.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "claim": claim_json(&outcome.claim),
                    "employee_void_journal_id": opt_u(outcome.employee_void_journal_id),
                    "card_void_journal_id": opt_u(outcome.card_void_journal_id),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ExpenseError::from)
}

/// `expenses.claim.sync` — converges the claim's reimbursement axis
/// from the employee open item's allocated total. `payment:reconcile`.
pub async fn sync_claim(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SyncSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let env = envelope(
        ctx,
        OP_SYNC,
        idempotency_key,
        serde_json::json!({ "claim_id": spec.claim_id.to_string() }),
        Some(claim_target(&spec.claim_id, None)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let claim = claims::sync(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "claim": claim_json(&claim) }),
                vec![bid("expense_claims", claim.claim_id)],
                vec![effect(
                    EFFECT_CLAIM,
                    "claim:0".into(),
                    Some(claim.book_id),
                    Some(claim.claim_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ExpenseError::from)
}

/// `expenses.card.clear` — converges the corporate-card clearing once
/// the card payable is fully allocated. `payment:reconcile`.
pub async fn clear_card(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CardClearSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let env = envelope(
        ctx,
        OP_CARD_CLEAR,
        idempotency_key,
        serde_json::json!({ "clearing_id": spec.clearing_id.to_string() }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let clearing = clearing::clear(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "clearing": {
                        "clearing_id": clearing.clearing_id.to_string(),
                        "claim_id": clearing.claim_id.to_string(),
                        "card_party_id": clearing.card_party_id.to_string(),
                        "card_open_item_id": clearing.card_open_item_id.to_string(),
                        "amount": money(&clearing.amount),
                        "currency": clearing.currency,
                        "state": clearing.state.as_str(),
                        "cleared_payment_id": opt_u(clearing.cleared_payment_id),
                        "cleared_at": clearing.cleared_at.map(|t| t.to_rfc3339()),
                    },
                }),
                vec![bid("expense_card_clearings", clearing.clearing_id)],
                vec![effect(
                    EFFECT_CLEARING,
                    "clearing:0".into(),
                    None,
                    Some(clearing.clearing_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ExpenseError::from)
}

// ---------------------------------------------------------------------------
// policy — the approved rate configuration
// ---------------------------------------------------------------------------

/// `expenses.policy.upsert` — append a new effective-dated profile
/// revision with its rate rows; `activate` retires the previous ACTIVE
/// profile in the same transaction. `policy:manage`.
pub async fn upsert_policy(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PolicyUpsertSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_POLICY_UPSERT,
        idempotency_key,
        serde_json::json!({
            "name": spec.name,
            "description": spec.description,
            "activate": spec.activate,
            "rates": spec.rates.iter().map(|r| serde_json::json!({
                "rate_kind": r.rate_kind.as_str(),
                "category": r.category,
                "currency": r.currency,
                "rate": r.rate,
                "unit": r.unit,
                "effective_from": r.effective_from.to_db_string(),
                "effective_to": r.effective_to.map(|d| d.to_db_string()),
            })).collect::<Vec<_>>(),
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = policy::upsert(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "profile": {
                        "profile_id": outcome.profile.profile_id.to_string(),
                        "name": outcome.profile.name,
                        "revision": outcome.profile.revision,
                        "status": outcome.profile.status.as_str(),
                        "activated_at": outcome.profile.activated_at.map(|t| t.to_rfc3339()),
                    },
                    "rate_count": outcome.rate_count,
                    "activated": outcome.activated,
                }),
                vec![bid("expense_policy_profiles", outcome.profile.profile_id)],
                vec![effect(
                    EFFECT_POLICY_PROFILE,
                    "policy-profile:0".into(),
                    None,
                    Some(outcome.profile.profile_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ExpenseError::from)
}

/// `expenses.policy.activate` — mark a DRAFT profile ACTIVE, retiring
/// every other ACTIVE profile of the entity in-tx. `policy:manage`.
pub async fn activate_policy(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PolicyActivateSpec,
) -> Result<Execution, ExpenseError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_POLICY_ACTIVATE,
        idempotency_key,
        serde_json::json!({ "profile_id": spec.profile_id.to_string() }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let profile = policy::activate(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ExpenseError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "profile": {
                        "profile_id": profile.profile_id.to_string(),
                        "name": profile.name,
                        "revision": profile.revision,
                        "status": profile.status.as_str(),
                        "activated_at": profile.activated_at.map(|t| t.to_rfc3339()),
                    },
                }),
                vec![bid("expense_policy_profiles", profile.profile_id)],
                vec![effect(
                    EFFECT_POLICY_PROFILE,
                    "policy-profile:0".into(),
                    None,
                    Some(profile.profile_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ExpenseError::from)
}
