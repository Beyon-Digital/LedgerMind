//! Service surface for the corrections lane — five typed commands, each
//! one `uow::execute` transaction (capability gate → envelope → handler
//! → effects + receipt). The composition itself lives in `engine`; this
//! file only wires commands, capabilities and declared effects.

use serde_json::json;
use uuid::Uuid;

use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution};
use crate::render::format_money;

use crate::finance::settlements::corrections::engine;
use crate::finance::settlements::corrections::types::*;
use crate::finance::settlements::error::SettlementError;
use crate::finance::settlements::withholding::WithholdingInput;

const EFFECT_CORRECTION: &str = "SETTLEMENT_CORRECTION";
const EFFECT_ALLOCATION: &str = "ALLOCATION_EVENT";
const EFFECT_JOURNAL: &str = "BOOK_JOURNAL";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
const EFFECT_PAYMENT: &str = "PAYMENT_RECORD";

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

fn posting_scope(
    book_id: Uuid,
    accounting_date: crate::finance::context::AccountingDate,
) -> Option<PostingScope> {
    Some(PostingScope {
        accounting_date,
        book_ids: vec![book_id],
    })
}

/// What `money_effects` reads off an engine outcome.
struct PaymentOutcomeView {
    payment_id: Option<Uuid>,
    settlement_id: Option<Uuid>,
    journal_id: Option<Uuid>,
    work_item_id: Option<Uuid>,
    allocations: Vec<Uuid>,
}

fn money_outcome(o: &crate::finance::settlements::payments::PaymentOutcome) -> PaymentOutcomeView {
    PaymentOutcomeView {
        payment_id: (!o.payment_id.is_nil()).then_some(o.payment_id),
        settlement_id: o.settlement_id,
        journal_id: o.journal_id,
        work_item_id: o.work_item_id,
        allocations: o.allocations.clone(),
    }
}

/// Business-ids + effects for a money outcome — payment, settlement,
/// allocation reversals and journals it touched.
fn money_effects(
    o: &PaymentOutcomeView,
    book: Uuid,
    clawback_journals: &[Uuid],
) -> (Vec<BusinessId>, Vec<NewEffect>) {
    let mut bids = Vec::new();
    let mut effects = Vec::new();
    if let Some(p) = o.payment_id {
        bids.push(bid("PAYMENT_RECORD", p));
        effects.push(effect(
            EFFECT_PAYMENT,
            "payment:0".into(),
            Some(book),
            Some(p.to_string()),
        ));
    }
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
        bids.push(bid(EFFECT_ALLOCATION, a));
        effects.push(effect(
            EFFECT_ALLOCATION,
            format!("allocation:{i}"),
            Some(book),
            Some(a.to_string()),
        ));
    }
    if let Some(j) = o.journal_id {
        bids.push(bid(EFFECT_JOURNAL, j));
        effects.push(effect(
            EFFECT_JOURNAL,
            "journal:0".into(),
            Some(book),
            Some(j.to_string()),
        ));
    }
    for (i, j) in clawback_journals.iter().enumerate() {
        bids.push(bid(EFFECT_JOURNAL, j));
        effects.push(effect(
            EFFECT_JOURNAL,
            format!("journal-clawback:{i}"),
            Some(book),
            Some(j.to_string()),
        ));
    }
    if let Some(w) = o.work_item_id {
        bids.push(bid(EFFECT_WORK_ITEM, w));
        effects.push(effect(
            EFFECT_WORK_ITEM,
            "work-item:0".into(),
            Some(book),
            Some(w.to_string()),
        ));
    }
    (bids, effects)
}

// ---------------------------------------------------------------------------
// corrections.credit.apply — apply a note settlement's residual to open
// items through the lane's locked allocation path.
// ---------------------------------------------------------------------------

/// AR credit note → `invoice:correct` (mirrors the receivables lane's
/// gate for a CreditNote source); AP debit note → `payment:record`
/// (mirrors the payables lane's single gate).
pub async fn apply_credit(
    registry: &crate::db::DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CreditApplySpec,
) -> Result<Execution, SettlementError> {
    let (cap, header_id) = match &spec.source {
        CreditSource::ArCreditNote { header_id } => (capability::INVOICE_CORRECT, *header_id),
        CreditSource::ApDebitNote { header_id } => (capability::PAYMENT_RECORD, *header_id),
    };
    require(ctx, cap)?;
    let env = envelope(
        ctx,
        command::CREDIT_APPLY,
        idempotency_key,
        json!({
            "source": match &spec.source {
                CreditSource::ArCreditNote { header_id } => json!({"ar_credit_note": header_id.to_string()}),
                CreditSource::ApDebitNote { header_id } => json!({"ap_debit_note": header_id.to_string()}),
            },
            "book_id": spec.book_id.to_string(),
            "targets": spec.targets.iter().map(|t| json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": format_money(&t.amount),
            })).collect::<Vec<_>>(),
        }),
        Some(CommandTarget {
            resource_kind: "commercial_document".into(),
            resource_id: header_id.to_string(),
            expected_version: None,
        }),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = engine::apply_credit(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let settlement_id: Uuid = outcome.result["settlement_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .unwrap_or_default();
            let mut bids = vec![bid("SETTLEMENT_SOURCE", settlement_id)];
            let mut effects = vec![effect(
                "SETTLEMENT_SOURCE",
                "settlement:0".into(),
                Some(spec.book_id),
                Some(settlement_id.to_string()),
            )];
            for (i, a) in outcome.allocations.iter().enumerate() {
                bids.push(bid(EFFECT_ALLOCATION, a));
                effects.push(effect(
                    EFFECT_ALLOCATION,
                    format!("allocation:{i}"),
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

// ---------------------------------------------------------------------------
// corrections.refund.apply — claw-back + linked money event.
// ---------------------------------------------------------------------------

/// `payment:reconcile` — mirrors C05's refund/chargeback gate.
pub async fn apply_refund(
    registry: &crate::db::DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RefundApplySpec,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let env = envelope(
        ctx,
        command::REFUND_APPLY,
        idempotency_key,
        json!({
            "original_payment_id": spec.original_payment_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "source_ref": spec.source_ref,
            "amount": format_money(&spec.amount),
            "accounting_date": spec.accounting_date.to_db_string(),
            "evidence_id": spec.evidence_id.map(|e| e.to_string()),
            "provider_source": spec.provider_source.as_ref().map(|p| json!({
                "provider": p.provider,
                "source_event_id": p.source_event_id,
            })),
            "reason": spec.reason,
            "chargeback": spec.chargeback,
            "clawback_allocations": spec.clawback_allocations.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
        }),
        Some(CommandTarget {
            resource_kind: "payment_records".into(),
            resource_id: spec.original_payment_id.to_string(),
            expected_version: None,
        }),
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = engine::apply_refund(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let book = spec.book_id;
            let clawback_journals: Vec<Uuid> = outcome.result["clawed_back"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| {
                            c["journal_id"]
                                .as_str()
                                .and_then(|s| Uuid::parse_str(s).ok())
                        })
                        .collect()
                })
                .unwrap_or_default();
            let (bids, effects) = money_effects(&money_outcome(&outcome), book, &clawback_journals);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

// ---------------------------------------------------------------------------
// corrections.payment.reverse — whole-event compensating reversal.
// ---------------------------------------------------------------------------

/// `payment:reconcile` — mirrors C05's allocation-reverse gate.
pub async fn reverse_payment(
    registry: &crate::db::DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PaymentReverseSpec,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let env = envelope(
        ctx,
        command::PAYMENT_REVERSE,
        idempotency_key,
        json!({
            "payment_id": spec.payment_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
            "reason": spec.reason,
            "evidence_id": spec.evidence_id.map(|e| e.to_string()),
        }),
        Some(CommandTarget {
            resource_kind: "payment_records".into(),
            resource_id: spec.payment_id.to_string(),
            expected_version: None,
        }),
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = engine::reverse_payment(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let book = spec.book_id;
            let correction_id: Uuid = outcome.result["correction_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .unwrap_or_default();
            let mut bids = vec![
                bid("PAYMENT_RECORD", spec.payment_id),
                bid(EFFECT_CORRECTION, correction_id),
            ];
            let mut effects = vec![
                effect(
                    EFFECT_PAYMENT,
                    "payment:0".into(),
                    Some(book),
                    Some(spec.payment_id.to_string()),
                ),
                effect(
                    EFFECT_CORRECTION,
                    "correction:0".into(),
                    Some(book),
                    Some(correction_id.to_string()),
                ),
            ];
            for (i, r) in outcome.result["reversed_allocations"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                if let Some(a) = r["allocation_id"].as_str() {
                    bids.push(bid(EFFECT_ALLOCATION, a));
                    effects.push(effect(
                        EFFECT_ALLOCATION,
                        format!("allocation:{i}"),
                        Some(book),
                        Some(a.to_string()),
                    ));
                }
                if let Some(j) = r["journal_id"].as_str() {
                    bids.push(bid(EFFECT_JOURNAL, j));
                    effects.push(effect(
                        EFFECT_JOURNAL,
                        format!("journal-reclass:{i}"),
                        Some(book),
                        Some(j.to_string()),
                    ));
                }
            }
            if let Some(j) = outcome.journal_id {
                bids.push(bid(EFFECT_JOURNAL, j));
                effects.push(effect(
                    EFFECT_JOURNAL,
                    "journal-mirror:0".into(),
                    Some(book),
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
// corrections.payment.correct — reversal + re-record, one identity.
// ---------------------------------------------------------------------------

/// `payment:reconcile` + `payment:record` — a correction composes the
/// reconcile (reversal) and the fresh record; both capabilities gate.
pub async fn correct_payment(
    registry: &crate::db::DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PaymentCorrectSpec,
) -> Result<Execution, SettlementError> {
    correct_payment_with_tax(registry, ctx, idempotency_key, spec, None).await
}

/// [`correct_payment`] that also says what becomes of the income tax on it:
/// `None` carries the original's forward, `Some(None)` drops it, and
/// `Some(Some(_))` states it anew.
pub async fn correct_payment_with_tax(
    registry: &crate::db::DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PaymentCorrectSpec,
    corrected_withholding: Option<Option<WithholdingInput>>,
) -> Result<Execution, SettlementError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    require(ctx, capability::PAYMENT_RECORD)?;
    let mut payload = json!({
        "original_payment_id": spec.original_payment_id.to_string(),
        "book_id": spec.book_id.to_string(),
        "accounting_date": spec.accounting_date.to_db_string(),
        "reason": spec.reason,
        "evidence_id": spec.evidence_id.map(|e| e.to_string()),
        "corrected_source_ref": spec.corrected_source_ref,
        "corrected_amount": format_money(&spec.corrected_amount),
        "corrected_party_id": spec.corrected_party_id.to_string(),
        "corrected_funding_account_id": spec.corrected_funding_account_id.to_string(),
        "corrected_channel": spec.corrected_channel.as_str(),
        "corrected_targets": spec.corrected_targets.iter().map(|t| json!({
            "open_item_id": t.open_item_id.to_string(),
            "amount": format_money(&t.amount),
        })).collect::<Vec<_>>(),
        "corrected_beneficiary_id": spec.corrected_beneficiary_id.map(|b| b.to_string()),
    });
    if let Some(stated) = &corrected_withholding {
        payload["corrected_withholding"] = stated
            .as_ref()
            .map_or(serde_json::Value::Null, WithholdingInput::payload);
    }
    let env = envelope(
        ctx,
        command::PAYMENT_CORRECT,
        idempotency_key,
        payload,
        Some(CommandTarget {
            resource_kind: "payment_records".into(),
            resource_id: spec.original_payment_id.to_string(),
            expected_version: None,
        }),
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = engine::correct_payment(
                tx,
                &inv.context,
                &inv,
                &spec,
                corrected_withholding.as_ref(),
            )
            .await
            .map_err(SettlementError::into_command)?;
            let book = spec.book_id;
            let correction_id: Uuid = outcome.result["correction_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .unwrap_or_default();
            let (mut bids, mut effects) = money_effects(&money_outcome(&outcome), book, &[]);
            bids.insert(0, bid("PAYMENT_RECORD", spec.original_payment_id));
            bids.push(bid(EFFECT_CORRECTION, correction_id));
            effects.push(effect(
                EFFECT_CORRECTION,
                "correction:0".into(),
                Some(book),
                Some(correction_id.to_string()),
            ));
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}

// ---------------------------------------------------------------------------
// corrections.credit.unwind — void-integrated settlement close.
// ---------------------------------------------------------------------------

/// AR credit note → `invoice:correct`; AP debit note → `payment:record`.
/// Journal-free — the void already carried the accounting mirror.
pub async fn unwind_credit(
    registry: &crate::db::DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CreditUnwindSpec,
) -> Result<Execution, SettlementError> {
    let (cap, header_id) = match &spec.source {
        CreditSource::ArCreditNote { header_id } => (capability::INVOICE_CORRECT, *header_id),
        CreditSource::ApDebitNote { header_id } => (capability::PAYMENT_RECORD, *header_id),
    };
    require(ctx, cap)?;
    let env = envelope(
        ctx,
        command::CREDIT_UNWIND,
        idempotency_key,
        json!({
            "source": match &spec.source {
                CreditSource::ArCreditNote { header_id } => json!({"ar_credit_note": header_id.to_string()}),
                CreditSource::ApDebitNote { header_id } => json!({"ap_debit_note": header_id.to_string()}),
            },
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
            "reason": spec.reason,
        }),
        Some(CommandTarget {
            resource_kind: "commercial_document".into(),
            resource_id: header_id.to_string(),
            expected_version: None,
        }),
        posting_scope(spec.book_id, spec.accounting_date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = engine::unwind_credit(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SettlementError::into_command)?;
            let book = spec.book_id;
            let mut bids = Vec::new();
            let mut effects = Vec::new();
            if let Some(s) = outcome.settlement_id {
                bids.push(bid("SETTLEMENT_SOURCE", s));
                effects.push(effect(
                    "SETTLEMENT_SOURCE",
                    "settlement:0".into(),
                    Some(book),
                    Some(s.to_string()),
                ));
            }
            if let Some(c) = outcome.result["correction_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                bids.push(bid(EFFECT_CORRECTION, c));
                effects.push(effect(
                    EFFECT_CORRECTION,
                    "correction:0".into(),
                    Some(book),
                    Some(c.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(SettlementError::from)
}
