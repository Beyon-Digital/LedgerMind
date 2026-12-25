//! The command surface of `finance::settlements` — every write is a
//! typed command through `uow::execute` (receipt + effects + audit in
//! the same tx). Commands that post a journal — money records, unapplied
//! applies, reversals, refunds/chargebacks, sandbox release — declare
//! `envelope.posting` so the UoW takes period guards in contract order
//! before the handler runs.
//!
//! Capability mapping (the fixed §8.1 vocabulary):
//! - `payments.receipt.record` / `payments.payment.record` → `payment:record`
//! - `payments.unapplied.apply` → `payment:record` (it allocates a recorded
//!   money event through the locked path)
//! - `payments.allocation.reverse` / `payments.refund.record` /
//!   `payments.chargeback.record` → `payment:reconcile`
//! - `payments.prepare` → `payment:prepare`
//! - `payments.approve` → `payment:approve`
//! - `payments.release` → `payment:release`
//! - reads → `party:read`

use rust_decimal::Decimal;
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
use crate::finance::context::AccountingDate;
use crate::render::format_money;

use super::error::SettlementError;
use super::intents;
use super::payments;
use super::types::*;
use super::withholding::{self, WithholdingInput};

const EFFECT_PAYMENT: &str = "PAYMENT_RECORD";
const EFFECT_INTENT: &str = "PAYMENT_INTENT";
const EFFECT_ALLOCATION: &str = "ALLOCATION_EVENT";
const EFFECT_JOURNAL: &str = "BOOK_JOURNAL";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
const EFFECT_EXTERNAL: &str = "EXTERNAL_EFFECT";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), SettlementError> {
    if !ctx.has_capability(cap) {
        return Err(SettlementError::forbidden(format!("capability:{cap}")));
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

fn record_payload(kind: PaymentKind, spec: &RecordSpec) -> serde_json::Value {
    serde_json::json!({
        "kind": kind.as_str(),
        "source_ref": spec.source_ref,
        "amount": format_money(&spec.amount),
        "currency": spec.currency,
        "party_id": spec.party_id.to_string(),
        "book_id": spec.book_id.to_string(),
        "funding_account_id": spec.funding_account_id.to_string(),
        "accounting_date": spec.accounting_date.to_db_string(),
        "channel": spec.channel.as_str(),
        "evidence_id": spec.evidence_id.map(|e| e.to_string()),
        "provider_source": spec.provider_source.as_ref().map(|p| serde_json::json!({
            "provider": p.provider,
            "source_event_id": p.source_event_id,
        })),
        "beneficiary_id": spec.beneficiary_id.map(|b| b.to_string()),
        "targets": spec.targets.iter().map(|t| serde_json::json!({
            "open_item_id": t.open_item_id.to_string(),
            "amount": format_money(&t.amount),
        })).collect::<Vec<_>>(),
    })
}

/// The payload with the tax on it, only when there is any: a request that says
/// nothing about tax keeps the digest it always had.
fn with_tax(mut payload: serde_json::Value, tax: Option<&WithholdingInput>) -> serde_json::Value {
    if let Some(tax) = tax {
        payload["withholding"] = tax.payload();
    }
    payload
}

fn payment_effects(o: &payments::PaymentOutcome, book: Uuid) -> (Vec<BusinessId>, Vec<NewEffect>) {
    let mut bids = vec![bid("PAYMENT_RECORD", o.payment_id)];
    let mut effects = vec![effect(
        EFFECT_PAYMENT,
        "payment:0".into(),
        Some(book),
        Some(o.payment_id.to_string()),
    )];
    if let Some(s) = o.settlement_id {
        bids.push(bid("SETTLEMENT_SOURCE", s));
        effects.push(effect(
            "SETTLEMENT_SOURCE",
            "settlement:0".into(),
            Some(book),
            Some(s.to_string()),
        ));
    }
    for (i, a) in o.allocations.iter().enumerate() {
        bids.push(bid("ALLOCATION_EVENT", a));
        effects.push(effect(
            EFFECT_ALLOCATION,
            format!("allocation:{i}"),
            Some(book),
            Some(a.to_string()),
        ));
    }
    if let Some(j) = o.journal_id {
        bids.push(bid("BOOK_JOURNAL", j));
        effects.push(effect(
            EFFECT_JOURNAL,
            "journal:0".into(),
            Some(book),
            Some(j.to_string()),
        ));
    }
    if let Some(w) = o.work_item_id {
        bids.push(bid("WORK_ITEM", w));
        effects.push(effect(
            EFFECT_WORK_ITEM,
            "work-item:0".into(),
            Some(book),
            Some(w.to_string()),
        ));
    }
    (bids, effects)
}

fn posting_scope(book_id: Uuid, accounting_date: AccountingDate) -> Option<PostingScope> {
    Some(PostingScope {
        accounting_date,
        book_ids: vec![book_id],
    })
}

// ---------------------------------------------------------------------------
// payments.receipt.record / payments.payment.record
// ---------------------------------------------------------------------------

/// `payments.receipt.record` — book an evidenced customer money event
/// and allocate it under the claim locks. `payment:record`.
pub async fn record_receipt(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RecordSpec,
) -> Result<Execution, SettlementError> {
    record_receipt_with_tax(registry, ctx, idempotency_key, spec, None).await
}

/// [`record_receipt`] from which the customer withheld income tax.
pub async fn record_receipt_with_tax(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RecordSpec,
    tax: Option<WithholdingInput>,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let env = envelope(
        ctx,
        command::RECEIPT_RECORD,
        idempotency_key,
        with_tax(record_payload(PaymentKind::Receipt, &spec), tax.as_ref()),
        None,
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = withholding::record(
                tx,
                &inv.context,
                &inv,
                PaymentKind::Receipt,
                &spec,
                tax.as_ref(),
            )
            .await
            .map_err(SettlementError::into_command)?;
            let (bids, effects) = payment_effects(&outcome, spec.book_id);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

/// `payments.payment.record` — book an evidenced vendor money-out event
/// and allocate it under the claim locks. `payment:record`.
pub async fn record_payment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RecordSpec,
) -> Result<Execution, SettlementError> {
    record_payment_with_tax(registry, ctx, idempotency_key, spec, None).await
}

/// [`record_payment`] on account, on which income tax is withheld.
pub async fn record_payment_with_tax(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RecordSpec,
    tax: Option<WithholdingInput>,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let env = envelope(
        ctx,
        command::PAYMENT_RECORD,
        idempotency_key,
        with_tax(record_payload(PaymentKind::Payment, &spec), tax.as_ref()),
        None,
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = withholding::record(
                tx,
                &inv.context,
                &inv,
                PaymentKind::Payment,
                &spec,
                tax.as_ref(),
            )
            .await
            .map_err(SettlementError::into_command)?;
            let (bids, effects) = payment_effects(&outcome, spec.book_id);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

// ---------------------------------------------------------------------------
// payments.unapplied.apply
// ---------------------------------------------------------------------------

/// `payments.unapplied.apply` — allocate the payment's settlement
/// residual onto open items through the locked path.
/// `payment:record`.
pub async fn apply_unapplied(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: UnappliedApplySpec,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let env = envelope(
        ctx,
        command::UNAPPLIED_APPLY,
        idempotency_key,
        serde_json::json!({
            "payment_id": spec.payment_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
            "targets": spec.targets.iter().map(|t| serde_json::json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": format_money(&t.amount),
            })).collect::<Vec<_>>(),
        }),
        Some(CommandTarget {
            resource_kind: "payment_records".to_string(),
            resource_id: spec.payment_id.to_string(),
            expected_version: spec.expected_version,
        }),
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = payments::apply_unapplied(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let (bids, effects) = payment_effects(&outcome, spec.book_id);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

// ---------------------------------------------------------------------------
// payments.allocation.reverse
// ---------------------------------------------------------------------------

/// `payments.allocation.reverse` — append the REVERSAL event through the
/// owning lane and reclass the money leg back to unapplied.
/// `payment:reconcile`.
pub async fn reverse_allocation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReverseSpec,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let env = envelope(
        ctx,
        command::ALLOCATION_REVERSE,
        idempotency_key,
        serde_json::json!({
            "allocation_id": spec.allocation_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
        }),
        Some(CommandTarget {
            resource_kind: "allocation_events".to_string(),
            resource_id: spec.allocation_id.to_string(),
            expected_version: None,
        }),
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = payments::reverse(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let mut bids = vec![bid("ALLOCATION_EVENT", spec.allocation_id)];
            let mut effects = vec![effect(
                EFFECT_ALLOCATION,
                "reversal:0".into(),
                Some(spec.book_id),
                Some(spec.allocation_id.to_string()),
            )];
            if let Some(j) = outcome.journal_id {
                bids.push(bid("BOOK_JOURNAL", j));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "journal:0".into(),
                    Some(spec.book_id),
                    Some(j.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

// ---------------------------------------------------------------------------
// payments.refund.record / payments.chargeback.record
// ---------------------------------------------------------------------------

fn money_out_payload(
    kind: PaymentKind,
    original: Uuid,
    source_ref: &str,
    amount: Decimal,
    accounting_date: AccountingDate,
) -> serde_json::Value {
    serde_json::json!({
        "kind": kind.as_str(),
        "original_payment_id": original.to_string(),
        "source_ref": source_ref,
        "amount": format_money(&amount),
        "accounting_date": accounting_date.to_db_string(),
    })
}

/// `payments.refund.record` — pay unapplied cash back to the customer
/// (separate money-OUT event; `payment:reconcile`).
pub async fn record_refund(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RefundSpec,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let book = spec.book_id;
    let env = envelope(
        ctx,
        command::REFUND_RECORD,
        idempotency_key,
        money_out_payload(
            PaymentKind::Refund,
            spec.original_payment_id,
            &spec.source_ref,
            spec.amount,
            spec.accounting_date,
        ),
        Some(CommandTarget {
            resource_kind: "payment_records".to_string(),
            resource_id: spec.original_payment_id.to_string(),
            expected_version: None,
        }),
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = payments::refund(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let (bids, effects) = payment_effects(&outcome, book);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

/// `payments.chargeback.record` — record the bank clawback as a separate
/// money-OUT event and raise the review WorkItem (`payment:reconcile`).
pub async fn record_chargeback(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ChargebackSpec,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let book = spec.book_id;
    let env = envelope(
        ctx,
        command::CHARGEBACK_RECORD,
        idempotency_key,
        money_out_payload(
            PaymentKind::Chargeback,
            spec.original_payment_id,
            &spec.source_ref,
            spec.amount,
            spec.accounting_date,
        ),
        Some(CommandTarget {
            resource_kind: "payment_records".to_string(),
            resource_id: spec.original_payment_id.to_string(),
            expected_version: None,
        }),
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = payments::chargeback(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let (bids, effects) = payment_effects(&outcome, book);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

// ---------------------------------------------------------------------------
// payments.prepare / payments.approve / payments.release
// ---------------------------------------------------------------------------

/// `payments.prepare` — pin the execution material into an immutable
/// intent + digest and open the bound approval. `payment:prepare`.
pub async fn prepare(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PrepareSpec,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_PREPARE)?;
    let env = envelope(
        ctx,
        command::PREPARE,
        idempotency_key,
        serde_json::json!({
            "party_id": spec.party_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "beneficiary_id": spec.beneficiary_id.map(|b| b.to_string()),
            "paid_by": spec.paid_by.map(|p| p.as_str()),
            "paid_reference": spec.paid_reference,
            "funding_account_id": spec.funding_account_id.to_string(),
            "value_date": spec.value_date.to_db_string(),
            "connector": spec.connector.as_str(),
            "targets": spec.targets.iter().map(|t| serde_json::json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": format_money(&t.amount),
            })).collect::<Vec<_>>(),
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = intents::prepare(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let mut bids = vec![bid("PAYMENT_INTENT", outcome.intent_id)];
            let mut effects = vec![effect(
                EFFECT_INTENT,
                "intent:0".into(),
                Some(spec.book_id),
                Some(outcome.intent_id.to_string()),
            )];
            if let Some(a) = outcome.approval_id {
                bids.push(bid("APPROVAL", a));
                effects.push(effect(
                    "APPROVAL",
                    "approval:0".into(),
                    Some(spec.book_id),
                    Some(a.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

/// `payments.approve` — the authorized decision bound to the exact
/// intent digest. `payment:approve`.
pub async fn approve(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ApproveSpec,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_APPROVE)?;
    let env = envelope(
        ctx,
        command::APPROVE,
        idempotency_key,
        serde_json::json!({
            "intent_id": spec.intent_id.to_string(),
            "decision": spec.decision,
            "reason": spec.reason,
        }),
        Some(CommandTarget {
            resource_kind: "payment_intents".to_string(),
            resource_id: spec.intent_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = intents::approve(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let mut bids = vec![bid("PAYMENT_INTENT", outcome.intent_id)];
            let mut effects = vec![effect(
                EFFECT_INTENT,
                "intent:0".into(),
                None,
                Some(outcome.intent_id.to_string()),
            )];
            if let Some(e) = outcome.effect_id {
                bids.push(bid("EXTERNAL_EFFECT", e));
                effects.push(effect(
                    EFFECT_EXTERNAL,
                    "effect:0".into(),
                    None,
                    Some(e.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

/// `payments.release` — consume the bound approval and claim the staged
/// effect; sandbox executes in-tx, live parks at `RELEASE_DISABLED`.
/// `payment:release`. Posts the payment journal on the sandbox path.
pub async fn release(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReleaseSpec,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RELEASE)?;
    let env = envelope(
        ctx,
        command::RELEASE,
        idempotency_key,
        serde_json::json!({
            "intent_id": spec.intent_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
            "paid_reference": spec.paid_reference,
        }),
        Some(CommandTarget {
            resource_kind: "payment_intents".to_string(),
            resource_id: spec.intent_id.to_string(),
            expected_version: None,
        }),
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = intents::release(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let mut bids = vec![bid("PAYMENT_INTENT", outcome.intent_id)];
            let mut effects = vec![effect(
                EFFECT_INTENT,
                "intent:0".into(),
                Some(spec.book_id),
                Some(outcome.intent_id.to_string()),
            )];
            if let Some(e) = outcome.effect_id {
                bids.push(bid("EXTERNAL_EFFECT", e));
                effects.push(effect(
                    EFFECT_EXTERNAL,
                    "effect:0".into(),
                    Some(spec.book_id),
                    Some(e.to_string()),
                ));
            }
            if let Some(p) = outcome.payment_id {
                bids.push(bid("PAYMENT_RECORD", p));
                effects.push(effect(
                    EFFECT_PAYMENT,
                    "payment:0".into(),
                    Some(spec.book_id),
                    Some(p.to_string()),
                ));
            }
            if let Some(w) = outcome.work_item_id {
                bids.push(bid("WORK_ITEM", w));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    Some(spec.book_id),
                    Some(w.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

// ---------------------------------------------------------------------------
// reads — party:read
// ---------------------------------------------------------------------------

/// Read a payment record by id (`party:read`).
pub async fn get_payment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    payment_id: Uuid,
) -> Result<Option<PaymentRecord>, SettlementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = super::rows::get_payment(tx, &payment_id).await?;
            Ok(row.filter(|p| p.entity_id == entity_id))
        })
    })
    .await
}

/// Read a payment intent by id (`party:read`).
pub async fn get_intent(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    intent_id: Uuid,
) -> Result<Option<PaymentIntent>, SettlementError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = super::rows::get_intent(tx, &intent_id).await?;
            Ok(row.filter(|p| p.entity_id == entity_id))
        })
    })
    .await
}

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, SettlementError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c sea_orm::DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, SettlementError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(SettlementError::from)?;
            f(tx).await
        })
    })
    .await
}
