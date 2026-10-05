//! The command surface of `finance::payables` — every write is a typed
//! command through `uow::execute` (receipt + effects + audit + outbox in
//! the same tx). Commands that post a journal declare `envelope.posting`
//! so the UoW takes period guards in contract order before the handler —
//! post, write-off, reversal of a write-off, and allocation apply/reverse
//! on payment-backed settlements (the control↔advance reclass composed
//! from `settlements::payments`; document-sourced settlements carry no
//! parked cash and post nothing).
//!
//! Capability mapping (the fixed §8.1 vocabulary — contract-impact
//! records the proposed `ap:*` split):
//! - register / submit / cancel / resolve_duplicate → `bill:draft`
//! - decide → `bill:approve` (SoD: `requester_neq_approver` in the
//!   approver spec keeps submitter ≠ approver)
//! - post / materialize → `bill:post`
//! - apply → `payment:record`
//! - reverse → `payment:reconcile`
//! - write_off → `journal:adjust` (it posts an adjusting journal)
//! - hold / release_hold → `payment:prepare` (payment-prep brake)
//! - close → `payment:record`
//! - reads → `party:read`

use rust_decimal::Decimal;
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
use crate::finance::settlements::payments as settlement_payments;
use crate::finance::settlements::types::SettlementSide;

use super::allocations;
use super::bills;
use super::error::PayableError;
use super::lifecycle;
use super::materialize;
use super::rows;
use super::types::*;

/// Command-type vocabulary (the `command_type` on receipts).
pub const OP_REGISTER: &str = "payables.bill.register";
pub const OP_SUBMIT: &str = "payables.bill.submit";
pub const OP_DECIDE: &str = "payables.bill.decide";
pub const OP_POST: &str = bills::OP_POST;
pub const OP_CANCEL: &str = "payables.bill.cancel";
pub const OP_RESOLVE_DUPLICATE: &str = "payables.bill.resolve_duplicate";
pub const OP_MATERIALIZE: &str = "payables.open_item.materialize";
pub const OP_APPLY: &str = "payables.allocation.apply";
pub const OP_REVERSE: &str = "payables.allocation.reverse";
pub const OP_WRITE_OFF: &str = "payables.open_item.write_off";
pub const OP_HOLD: &str = "payables.open_item.hold";
pub const OP_RELEASE_HOLD: &str = "payables.open_item.release_hold";
pub const OP_CLOSE: &str = "payables.open_item.close";

const EFFECT_BILL: &str = "AP_BILL";
const EFFECT_OPEN_ITEM: &str = "AP_OPEN_ITEM";
const EFFECT_SETTLEMENT: &str = "AP_SETTLEMENT";
const EFFECT_ALLOCATION: &str = "AP_ALLOCATION";
const EFFECT_JOURNAL: &str = "BOOK_JOURNAL";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
const EFFECT_APPROVAL: &str = "APPROVAL";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), PayableError> {
    if !ctx.has_capability(cap) {
        return Err(PayableError::forbidden(format!("capability:{cap}")));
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

fn money(d: &Decimal) -> serde_json::Value {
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

fn bill_json(bill: &Bill) -> serde_json::Value {
    serde_json::json!({
        "bill_id": bill.bill_id.to_string(),
        "header_id": bill.header_id.to_string(),
        "party_id": bill.party_id.to_string(),
        "vendor_reference": bill.vendor_reference,
        "ref_serial": bill.ref_serial,
        "vendor_invoice_date": bill.vendor_invoice_date.to_db_string(),
        "currency": bill.currency,
        "declared_total": money(&bill.declared_total),
        "beneficiary_id": opt_u(bill.beneficiary_id),
        "beneficiary_revision": bill.beneficiary_revision,
        "lifecycle": bill.lifecycle.as_str(),
        "duplicate_state": bill.duplicate_state.as_str(),
        "duplicate_of_bill_id": opt_u(bill.duplicate_of_bill_id),
        "duplicate_work_item_id": opt_u(bill.duplicate_work_item_id),
        "approval_id": opt_u(bill.approval_id),
        "document_number": opt_s(bill.document_number.clone()),
        "open_item_id": opt_u(bill.open_item_id),
        "row_version": bill.row_version,
    })
}

// ---------------------------------------------------------------------------
// register
// ---------------------------------------------------------------------------

/// `payables.bill.register` — intake a received vendor bill: registers
/// the vendor's own reference against the DRAFT commercial document,
/// dedupes identical re-registration, parks different-facts collisions
/// as a required `payables.duplicate_conflict` WorkItem, and fuzzy-flags
/// near-matches as SUSPECT with a `payables.duplicate_review` WorkItem.
/// `bill:draft`.
pub async fn register_bill(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RegisterSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_REGISTER,
        idempotency_key,
        serde_json::json!({
            "header_id": spec.header_id.to_string(),
            "vendor_reference": spec.vendor_reference,
            "vendor_invoice_date": spec.vendor_invoice_date.to_db_string(),
            "evidence_id": opt_u(spec.evidence_id),
            "beneficiary_id": opt_u(spec.beneficiary_id),
            "allow_ref_collision": spec.allow_ref_collision,
        }),
        Some(CommandTarget {
            resource_kind: "commercial_document".to_string(),
            resource_id: spec.header_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = bills::register(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            let mut bids = vec![];
            let mut effects = Vec::new();
            if let Some(bill) = &outcome.bill {
                bids.push(bid("AP_BILL", bill.bill_id));
                effects.push(effect(
                    EFFECT_BILL,
                    "bill:0".into(),
                    None,
                    Some(bill.bill_id.to_string()),
                ));
            }
            if let Some(wi) = outcome.work_item_id {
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
                    "bill": outcome.bill.as_ref().map(bill_json),
                    "created": outcome.created,
                    "deduplicated": !outcome.created && outcome.bill.is_some()
                        && !outcome.duplicate_conflict,
                    "duplicate_of_bill_id": opt_u(outcome.duplicate_of_bill_id),
                    "duplicate_conflict": outcome.duplicate_conflict,
                    "work_item_id": opt_u(outcome.work_item_id),
                    "suspect_of_bill_id": opt_u(outcome.suspect_of_bill_id),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

// ---------------------------------------------------------------------------
// submit — bind the intended post into an approval request
// ---------------------------------------------------------------------------

/// `payables.bill.submit` — binds the would-be post's digest into a P10
/// approval (capability `bill:approve`, SoD `requester_neq_approver`)
/// and raises its approval WorkItem. `bill:draft` (the requester side).
pub async fn submit_bill(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SubmitSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_SUBMIT,
        idempotency_key,
        serde_json::json!({
            "bill_id": spec.bill_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = bills::submit(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            let mut effects = vec![
                effect(
                    EFFECT_BILL,
                    "bill:0".into(),
                    None,
                    Some(outcome.bill.bill_id.to_string()),
                ),
                effect(
                    EFFECT_APPROVAL,
                    "approval:0".into(),
                    None,
                    Some(outcome.approval_id.to_string()),
                ),
            ];
            let mut bids = vec![
                bid("AP_BILL", outcome.bill.bill_id),
                bid("APPROVAL", outcome.approval_id),
            ];
            if let Some(wi) = outcome.work_item_id {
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
                    "bill": bill_json(&outcome.bill),
                    "approval_id": outcome.approval_id.to_string(),
                    "deduplicated": outcome.deduplicated,
                    "work_item_id": opt_u(outcome.work_item_id),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

// ---------------------------------------------------------------------------
// decide — the approver's typed decision
// ---------------------------------------------------------------------------

/// `payables.bill.decide` — APPROVE moves the bill to APPROVED; REJECT
/// terminalizes it REJECTED. `bill:approve`.
pub async fn decide_bill(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DecideSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_DECIDE,
        idempotency_key,
        serde_json::json!({
            "bill_id": spec.bill_id.to_string(),
            "decision": spec.decision,
            "reason": spec.reason,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = bills::decide(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            match outcome {
                bills::DecideOutcome::Applied {
                    bill,
                    approval_state,
                } => Ok(uow::succeeded(
                    serde_json::json!({
                        "bill": bill_json(&bill),
                        "approval_state": approval_state.as_str(),
                    }),
                    vec![bid("AP_BILL", bill.bill_id)],
                    vec![effect(
                        EFFECT_BILL,
                        "bill:0".into(),
                        None,
                        Some(bill.bill_id.to_string()),
                    )],
                )),
                // The expiry mark is written inside decide — the DENIED
                // receipt records it so both commit together.
                bills::DecideOutcome::Expired => Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "approval_expired",
                    "the approval request expired before the decision landed",
                    serde_json::json!({ "approval_state": "EXPIRED" }),
                )),
            }
        })
    })
    .await
    .map_err(PayableError::from)
}

// ---------------------------------------------------------------------------
// post — issue the bound draft + open the payable item
// ---------------------------------------------------------------------------

/// `payables.bill.post` — the approval-bound typed transition: verifies
/// the bound digest + beneficiary pin, issues the draft through C02
/// (which re-verifies and consumes the approval), materializes the
/// payable open item, stamps the bill POSTED. `bill:post`.
pub async fn post_bill(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PostSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::BILL_POST)?;
    // The envelope's digest is exactly the digest the approval bound —
    // `post_intent_envelope` builds the canonical post material from the
    // spec alone; only the idempotency key, correlation ids, and the
    // declared posting scope ride on top (none are digest material).
    let mut env = bills::post_intent_envelope(
        ctx,
        &spec.bill_id,
        &spec.header_id,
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
            let outcome = bills::post(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "bill": bill_json(&outcome.bill),
                    "open_item_id": outcome.open_item_id.to_string(),
                    "journal_id": outcome.journal_id.to_string(),
                    "journal_number": opt_s(outcome.journal_number),
                    "document_number": outcome.document_number,
                    "snapshot_digest": outcome.snapshot_digest,
                }),
                vec![
                    bid("AP_BILL", outcome.bill.bill_id),
                    bid("AP_OPEN_ITEM", outcome.open_item_id),
                    bid("BOOK_JOURNAL", outcome.journal_id),
                ],
                vec![
                    effect(
                        EFFECT_BILL,
                        "bill:0".into(),
                        None,
                        Some(outcome.bill.bill_id.to_string()),
                    ),
                    effect(
                        EFFECT_OPEN_ITEM,
                        "open-item:0".into(),
                        Some(spec.book_id),
                        Some(outcome.open_item_id.to_string()),
                    ),
                    effect(
                        EFFECT_JOURNAL,
                        "journal:0".into(),
                        Some(spec.book_id),
                        Some(outcome.journal_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

// ---------------------------------------------------------------------------
// cancel + duplicate resolution
// ---------------------------------------------------------------------------

/// `payables.bill.cancel` — discards the intake before posting; a live
/// approval revokes when the canceller is its requester. `bill:draft`.
pub async fn cancel_bill(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CancelSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_CANCEL,
        idempotency_key,
        serde_json::json!({
            "bill_id": spec.bill_id.to_string(),
            "reason": spec.reason,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let bill = bills::cancel(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "bill": bill_json(&bill) }),
                vec![bid("AP_BILL", bill.bill_id)],
                vec![effect(
                    EFFECT_BILL,
                    "bill:0".into(),
                    None,
                    Some(bill.bill_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

/// `payables.bill.resolve_duplicate` — the reviewer's typed decision on
/// a SUSPECT bill: CONFIRM terminalizes it DUPLICATE (never postable);
/// LEGITIMATE clears the flag to OVERRIDDEN. `bill:draft`.
pub async fn resolve_duplicate_bill(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ResolveDuplicateSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_RESOLVE_DUPLICATE,
        idempotency_key,
        serde_json::json!({
            "bill_id": spec.bill_id.to_string(),
            "decision": spec.decision,
            "reason": spec.reason,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let bill = bills::resolve_duplicate(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "bill": bill_json(&bill) }),
                vec![bid("AP_BILL", bill.bill_id)],
                vec![effect(
                    EFFECT_BILL,
                    "bill:0".into(),
                    None,
                    Some(bill.bill_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

// ---------------------------------------------------------------------------
// materialize
// ---------------------------------------------------------------------------

/// `payables.open_item.materialize` — converges the issued document's
/// payable side effects idempotently: BILL → open item (and the bill's
/// POSTED stamp), DEBIT_NOTE → settlement source. `bill:post`.
pub async fn materialize_open_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MaterializeSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::BILL_POST)?;
    let env = envelope(
        ctx,
        OP_MATERIALIZE,
        idempotency_key,
        serde_json::json!({ "header_id": spec.header_id.to_string() }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = materialize::materialize(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            let mut result = serde_json::json!({
                "header_id": outcome.header_id.to_string(),
                "kind": outcome.kind.as_str(),
                "created": outcome.created,
            });
            let mut effects = Vec::new();
            let mut bids = vec![];
            if let Some(id) = outcome.open_item_id {
                result["open_item_id"] = id.to_string().into();
                bids.push(bid("AP_OPEN_ITEM", id));
                effects.push(effect(
                    EFFECT_OPEN_ITEM,
                    "open-item:0".into(),
                    None,
                    Some(id.to_string()),
                ));
            }
            if let Some(id) = outcome.settlement_id {
                result["settlement_id"] = id.to_string().into();
                bids.push(bid("AP_SETTLEMENT", id));
                effects.push(effect(
                    EFFECT_SETTLEMENT,
                    "settlement:0".into(),
                    None,
                    Some(id.to_string()),
                ));
            }
            Ok(uow::succeeded(result, bids, effects))
        })
    })
    .await
    .map_err(PayableError::from)
}

// ---------------------------------------------------------------------------
// apply / reverse
// ---------------------------------------------------------------------------

/// `payables.allocation.apply` — allocate a settlement's residual onto
/// payable open items under the claim locks: a declared `PAYMENT`
/// (beneficiary pin re-verified — a bank-detail move blocks it), or a
/// vendor `DEBIT_NOTE`. `payment:record`.
pub async fn apply_allocation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ApplySpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let payload = match &spec.source {
        SettlementSourceSpec::Payment {
            source_ref,
            declared_total,
            accounting_date,
            beneficiary_id,
        } => serde_json::json!({
            "source": {
                "kind": "PAYMENT",
                "source_ref": source_ref,
                "declared_total": crate::render::format_money(declared_total),
                "accounting_date": accounting_date.to_db_string(),
                "beneficiary_id": opt_u(*beneficiary_id),
            },
            "targets": spec.targets.iter().map(|t| serde_json::json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": crate::render::format_money(&t.amount),
            })).collect::<Vec<_>>(),
        }),
        SettlementSourceSpec::DebitNote { debit_header_id } => serde_json::json!({
            "source": { "kind": "DEBIT_NOTE", "debit_header_id": debit_header_id.to_string() },
            "targets": spec.targets.iter().map(|t| serde_json::json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": crate::render::format_money(&t.amount),
            })).collect::<Vec<_>>(),
        }),
    };
    // Payment-sourced applies can post the control→vendor-advance reclass
    // when the settlement is parked cash — the UoW needs the settlement's
    // book before it can take its period guard in contract order. A
    // settlement that does not exist yet (lazy create) can never be
    // payment-backed.
    let posting = match &spec.source {
        SettlementSourceSpec::Payment {
            source_ref,
            accounting_date,
            ..
        } => settlement_book(registry, ctx, SettlementKind::Payment, source_ref)
            .await?
            .map(|book_id| PostingScope {
                accounting_date: *accounting_date,
                book_ids: vec![book_id],
            }),
        SettlementSourceSpec::DebitNote { .. } => None,
    };
    let env = envelope(ctx, OP_APPLY, idempotency_key, payload, None, posting);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = allocations::apply(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            // Parked-cash reclass — the same journal leg
            // `payments.unapplied.apply` posts; `None` for settlements
            // that never carried a payment record (lazy payments,
            // debit-note documents — nothing was parked to reclass).
            let applied = outcome
                .allocations
                .iter()
                .fold(Decimal::ZERO, |acc, a| acc + a.amount);
            let leg = match &spec.source {
                SettlementSourceSpec::Payment { accounting_date, .. } => {
                    settlement_payments::reclass_apply_for_settlement(
                        tx,
                        &inv,
                        SettlementSide::Ap,
                        &outcome.settlement_id,
                        applied,
                        &outcome.residual,
                        accounting_date,
                    )
                    .await
                    .map_err(crate::finance::settlements::error::SettlementError::into_command)?
                }
                SettlementSourceSpec::DebitNote { .. } => None,
            };
            let mut effects = vec![effect(
                EFFECT_SETTLEMENT,
                "settlement:0".into(),
                None,
                Some(outcome.settlement_id.to_string()),
            )];
            let mut bids = vec![bid("AP_SETTLEMENT", outcome.settlement_id)];
            for (i, a) in outcome.allocations.iter().enumerate() {
                effects.push(effect(
                    EFFECT_ALLOCATION,
                    format!("allocation:{i}"),
                    None,
                    Some(a.allocation_id.to_string()),
                ));
                bids.push(bid("AP_ALLOCATION", a.allocation_id));
                bids.push(bid("AP_OPEN_ITEM", a.open_item_id));
            }
            if let Some(leg) = &leg {
                bids.push(bid("BOOK_JOURNAL", leg.journal_id));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "journal:0".into(),
                    Some(leg.book_id),
                    Some(leg.journal_id.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "settlement_id": outcome.settlement_id.to_string(),
                    "settlement_created": outcome.settlement_created,
                    "settlement_residual": money(&outcome.residual),
                    "settlement_exhausted": outcome.exhausted,
                    "allocations": outcome.allocations.iter().map(|a| serde_json::json!({
                        "open_item_id": a.open_item_id.to_string(),
                        "allocation_id": a.allocation_id.to_string(),
                        "amount": money(&a.amount),
                        "open_amount": money(&a.open_amount),
                        "lifecycle": a.lifecycle.as_str(),
                    })).collect::<Vec<_>>(),
                    "payment_id": opt_u(leg.as_ref().map(|l| l.payment_id)),
                    "journal_id": opt_u(leg.as_ref().map(|l| l.journal_id)),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

/// `payables.allocation.reverse` — undoes one APPLY event; write-off
/// reversals post the mirrored journal in the same commit.
/// `payment:reconcile`.
pub async fn reverse_allocation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReverseSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let env = envelope(
        ctx,
        OP_REVERSE,
        idempotency_key,
        serde_json::json!({
            "allocation_id": spec.allocation_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
        }),
        None,
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = allocations::reverse(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            // Mirror the apply-side reclass: parked cash moves back to
            // vendor advance when the allocation consumed a
            // payment-backed settlement (`payments.allocation.reverse`
            // semantics).
            let leg = settlement_payments::reclass_reverse_for_settlement(
                tx,
                &inv,
                SettlementSide::Ap,
                &outcome.allocation_id,
                &outcome.settlement_id,
                outcome.amount,
                &outcome.settlement_residual,
                &spec.book_id,
                &spec.accounting_date,
            )
            .await
            .map_err(crate::finance::settlements::error::SettlementError::into_command)?;
            let mut effects = vec![
                effect(
                    EFFECT_ALLOCATION,
                    "reversal:0".into(),
                    None,
                    Some(outcome.reversal_id.to_string()),
                ),
                effect(
                    EFFECT_OPEN_ITEM,
                    "open-item:0".into(),
                    None,
                    Some(outcome.open_item_id.to_string()),
                ),
            ];
            let mut bids = vec![
                bid("AP_ALLOCATION", outcome.reversal_id),
                bid("AP_OPEN_ITEM", outcome.open_item_id),
                bid("AP_SETTLEMENT", outcome.settlement_id),
            ];
            if let Some(jid) = outcome.reversal_journal_id {
                bids.push(bid("BOOK_JOURNAL", jid));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "journal:0".into(),
                    Some(spec.book_id),
                    Some(jid.to_string()),
                ));
            }
            if let Some(leg) = &leg {
                bids.push(bid("BOOK_JOURNAL", leg.journal_id));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "journal:reclass".into(),
                    Some(leg.book_id),
                    Some(leg.journal_id.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "allocation_id": outcome.allocation_id.to_string(),
                    "reversal_id": outcome.reversal_id.to_string(),
                    "open_item_id": outcome.open_item_id.to_string(),
                    "settlement_id": outcome.settlement_id.to_string(),
                    "amount": money(&outcome.amount),
                    "open_amount": money(&outcome.item_open_amount),
                    "item_lifecycle": outcome.item_lifecycle.as_str(),
                    "settlement_residual": money(&outcome.settlement_residual),
                    "reversal_journal_id": opt_u(outcome.reversal_journal_id),
                    "payment_id": opt_u(leg.as_ref().map(|l| l.payment_id)),
                    "journal_id": opt_u(leg.as_ref().map(|l| l.journal_id)),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

// ---------------------------------------------------------------------------
// write-off / hold / close
// ---------------------------------------------------------------------------

/// `payables.open_item.write_off` — full-residual vendor-debt relief:
/// posts `DR AP control / CR revenue-default`, absorbs the residual
/// through a WRITE_OFF settlement allocation. `journal:adjust`.
pub async fn write_off(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: WriteOffSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_WRITE_OFF,
        idempotency_key,
        serde_json::json!({
            "open_item_id": spec.open_item_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
            "reason": spec.reason,
        }),
        None,
        Some(PostingScope {
            accounting_date: spec.accounting_date,
            book_ids: vec![spec.book_id],
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = lifecycle::write_off(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "open_item_id": outcome.open_item_id.to_string(),
                    "settlement_id": outcome.settlement_id.to_string(),
                    "allocation_id": outcome.allocation_id.to_string(),
                    "journal_id": outcome.journal_id.to_string(),
                    "journal_number": outcome.journal_number,
                    "written_off_amount": money(&outcome.written_off_amount),
                }),
                vec![
                    bid("AP_OPEN_ITEM", outcome.open_item_id),
                    bid("AP_SETTLEMENT", outcome.settlement_id),
                    bid("AP_ALLOCATION", outcome.allocation_id),
                    bid("BOOK_JOURNAL", outcome.journal_id),
                ],
                vec![
                    effect(
                        EFFECT_OPEN_ITEM,
                        "open-item:0".into(),
                        Some(spec.book_id),
                        Some(outcome.open_item_id.to_string()),
                    ),
                    effect(
                        EFFECT_JOURNAL,
                        "journal:0".into(),
                        Some(spec.book_id),
                        Some(outcome.journal_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

/// `payables.open_item.hold` — parks an open item for payment review:
/// the hold blocks allocation and raises the payables WorkItem.
/// `payment:prepare`.
pub async fn hold(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: HoldSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::PAYMENT_PREPARE)?;
    let env = envelope(
        ctx,
        OP_HOLD,
        idempotency_key,
        serde_json::json!({
            "open_item_id": spec.open_item_id.to_string(),
            "reason": spec.reason,
            "due_at": spec.due_at.map(|d| d.to_rfc3339()),
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = lifecycle::hold(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "open_item_id": outcome.open_item_id.to_string(),
                    "work_item_id": outcome.work_item_id.to_string(),
                    "work_item_created": outcome.work_item_created,
                }),
                vec![
                    bid("AP_OPEN_ITEM", outcome.open_item_id),
                    bid("WORK_ITEM", outcome.work_item_id),
                ],
                vec![
                    effect(
                        EFFECT_OPEN_ITEM,
                        "open-item:0".into(),
                        None,
                        Some(outcome.open_item_id.to_string()),
                    ),
                    effect(
                        EFFECT_WORK_ITEM,
                        "work-item:0".into(),
                        None,
                        Some(outcome.work_item_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

/// `payables.open_item.release_hold` — clears the hold and resolves the
/// item's payables WorkItems. `payment:prepare`.
pub async fn release_hold(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReleaseHoldSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::PAYMENT_PREPARE)?;
    let env = envelope(
        ctx,
        OP_RELEASE_HOLD,
        idempotency_key,
        serde_json::json!({
            "open_item_id": spec.open_item_id.to_string(),
            "resolution": spec.resolution,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = lifecycle::release_hold(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "open_item_id": outcome.open_item_id.to_string(),
                    "lifecycle": outcome.lifecycle.as_str(),
                    "hold_state": outcome.hold_state.as_str(),
                }),
                vec![bid("AP_OPEN_ITEM", outcome.open_item_id)],
                vec![effect(
                    EFFECT_OPEN_ITEM,
                    "open-item:0".into(),
                    None,
                    Some(outcome.open_item_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

/// `payables.open_item.close` — terminal close: manual on zero residual,
/// VOID_ABSORB when the origin document voided. `payment:record`.
pub async fn close(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CloseSpec,
) -> Result<Execution, PayableError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let env = envelope(
        ctx,
        OP_CLOSE,
        idempotency_key,
        serde_json::json!({
            "open_item_id": spec.open_item_id.to_string(),
            "reason": spec.reason,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = lifecycle::close(tx, &inv.context, &inv, &spec)
                .await
                .map_err(PayableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "open_item_id": outcome.open_item_id.to_string(),
                    "lifecycle": outcome.lifecycle.as_str(),
                    "hold_state": outcome.hold_state.as_str(),
                }),
                vec![bid("AP_OPEN_ITEM", outcome.open_item_id)],
                vec![effect(
                    EFFECT_OPEN_ITEM,
                    "open-item:0".into(),
                    None,
                    Some(outcome.open_item_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(PayableError::from)
}

// ---------------------------------------------------------------------------
// reads — plain tenant-scoped queries (no receipts)
// ---------------------------------------------------------------------------

/// The apply envelope's posting scope needs the settlement's book
/// before `uow::execute` runs — a plain read (no lock) on the
/// payment-sourced settlement's `book_id`. `None` means the settlement
/// does not exist yet, i.e. the command may lazily create it and the
/// apply cannot post a reclass at all.
async fn settlement_book(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    kind: SettlementKind,
    source_ref: &str,
) -> Result<Option<Uuid>, PayableError> {
    let entity = ctx.entity_id();
    let source_ref = source_ref.to_string();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            rows::get_settlement_by_ref(tx, &entity, kind, &source_ref)
                .await
                .map(|s| s.and_then(|s| s.book_id))
        })
    })
    .await
}

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, PayableError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, PayableError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(PayableError::from)?;
            f(tx).await
        })
    })
    .await
}

/// `payables.bill.get` — the bill plus its lifecycle event journal.
#[derive(Debug)]
pub struct BillDetail {
    pub bill: Bill,
    pub events: Vec<BillEvent>,
}

pub async fn get_bill(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    bill_id: Uuid,
) -> Result<Option<BillDetail>, PayableError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(bill) = rows::get_bill(tx, &entity_id, &bill_id).await? else {
                return Ok(None);
            };
            let events = rows::list_bill_events(tx, &bill.bill_id).await?;
            Ok(Some(BillDetail { bill, events }))
        })
    })
    .await
}

/// `payables.bill.list` — filtered keyset read (vendor-invoice-date order).
pub async fn list_bills(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    filter: rows::BillFilter,
) -> Result<(Vec<Bill>, Option<String>), PayableError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let bills = rows::list_bills(tx, &entity_id, &filter).await?;
            let next = if bills.len() as i64 == filter.limit.clamp(1, 200) {
                bills.last().map(rows::bill_cursor)
            } else {
                None
            };
            Ok((bills, next))
        })
    })
    .await
}

/// The detail view the controller's GET renders — the item plus its
/// full allocation event stream and lifecycle journal.
#[derive(Debug)]
pub struct OpenItemDetail {
    pub item: OpenItem,
    pub allocations: Vec<AllocationEvent>,
    pub events: Vec<OpenItemEvent>,
}

/// `payables.open_item.get` — detail read.
pub async fn get_open_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    open_item_id: Uuid,
) -> Result<Option<OpenItemDetail>, PayableError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(item) = rows::get_open_item(tx, &entity_id, &open_item_id).await? else {
                return Ok(None);
            };
            let allocations = rows::list_allocations_for_item(tx, &item.open_item_id).await?;
            let events = rows::list_item_events(tx, &item.open_item_id).await?;
            Ok(Some(OpenItemDetail {
                item,
                allocations,
                events,
            }))
        })
    })
    .await
}

/// `payables.open_item.get_by_document` — resolve by origin header.
pub async fn get_open_item_by_header(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    origin_header_id: Uuid,
) -> Result<Option<OpenItemDetail>, PayableError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(item) =
                rows::get_open_item_by_header(tx, &entity_id, &origin_header_id).await?
            else {
                return Ok(None);
            };
            let allocations = rows::list_allocations_for_item(tx, &item.open_item_id).await?;
            let events = rows::list_item_events(tx, &item.open_item_id).await?;
            Ok(Some(OpenItemDetail {
                item,
                allocations,
                events,
            }))
        })
    })
    .await
}

/// `payables.open_item.list` — filtered keyset read (due-date order).
pub async fn list_open_items(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    filter: rows::OpenItemFilter,
) -> Result<(Vec<OpenItem>, Option<String>), PayableError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let items = rows::list_open_items(tx, &entity_id, &filter).await?;
            let next = if items.len() as i64 == filter.limit.clamp(1, 200) {
                items.last().map(rows::list_cursor)
            } else {
                None
            };
            Ok((items, next))
        })
    })
    .await
}

/// `payables.settlement.get` — the counterpart read (residual +
/// allocations for statement rendering).
#[derive(Debug)]
pub struct SettlementDetail {
    pub settlement: SettlementSource,
    pub allocations: Vec<AllocationEvent>,
}

pub async fn get_settlement(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    settlement_id: Uuid,
) -> Result<Option<SettlementDetail>, PayableError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(settlement) = rows::get_settlement(tx, &entity_id, &settlement_id).await?
            else {
                return Ok(None);
            };
            let allocations =
                rows::list_allocations_for_settlement(tx, &settlement.settlement_id).await?;
            Ok(Some(SettlementDetail {
                settlement,
                allocations,
            }))
        })
    })
    .await
}

/// `payables.vendor.statement` — one vendor's open items + settlement
/// sources (the vendor-statement read §11.2 asks for).
#[derive(Debug)]
pub struct VendorStatement {
    pub items: Vec<OpenItem>,
    pub settlements: Vec<SettlementSource>,
}

pub async fn vendor_statement(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    party_id: Uuid,
) -> Result<VendorStatement, PayableError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let items = rows::list_open_items(
                tx,
                &entity_id,
                &rows::OpenItemFilter {
                    party_id: Some(party_id),
                    lifecycle: None,
                    hold_state: None,
                    cursor: None,
                    limit: 200,
                },
            )
            .await?;
            let settlements = rows::list_settlements_for_party(tx, &entity_id, &party_id).await?;
            Ok(VendorStatement { items, settlements })
        })
    })
    .await
}
