//! The command surface of `finance::receivables` — every write is a typed
//! command through `uow::execute` (receipt + effects + audit + outbox in
//! the same tx). Commands that post a journal declare `envelope.posting`
//! so the UoW takes period guards in contract order before the handler —
//! write-off, reversal of a write-off, and allocation apply/reverse on
//! payment-backed settlements (the advance↔control reclass composed from
//! `settlements::payments`; document-sourced settlements carry no parked
//! cash and post nothing).
//!
//! Capability mapping (the fixed §8.1 vocabulary — no receivables token
//! exists yet; contract-impact records the proposed `ar:*` split):
//! - materialize / quote.convert → `invoice:issue` / `invoice:draft`
//! - apply (receipt) / dispute / promise / resolve / close → `payment:record`
//! - apply (credit note) → `invoice:correct`
//! - reverse → `payment:reconcile`
//! - write_off → `journal:adjust` (it posts an adjusting journal)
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
use super::conversions;
use super::error::ReceivableError;
use super::lifecycle;
use super::materialize;
use super::rows;
use super::types::*;

/// Command-type vocabulary (the `command_type` on receipts).
pub const OP_MATERIALIZE: &str = "receivables.open_item.materialize";
pub const OP_APPLY: &str = "receivables.allocation.apply";
pub const OP_REVERSE: &str = "receivables.allocation.reverse";
pub const OP_WRITE_OFF: &str = "receivables.open_item.write_off";
pub const OP_DISPUTE: &str = "receivables.open_item.dispute";
pub const OP_RESOLVE_DISPUTE: &str = "receivables.open_item.resolve_dispute";
pub const OP_PROMISE: &str = "receivables.open_item.promise";
pub const OP_CLOSE: &str = "receivables.open_item.close";
pub const OP_CONVERT_QUOTE: &str = "receivables.quote.convert";

const EFFECT_OPEN_ITEM: &str = "AR_OPEN_ITEM";
const EFFECT_SETTLEMENT: &str = "AR_SETTLEMENT";
const EFFECT_ALLOCATION: &str = "AR_ALLOCATION";
const EFFECT_JOURNAL: &str = "BOOK_JOURNAL";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
const EFFECT_CONVERSION: &str = "AR_DOCUMENT_CONVERSION";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ReceivableError> {
    if !ctx.has_capability(cap) {
        return Err(ReceivableError::forbidden(format!("capability:{cap}")));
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

// ---------------------------------------------------------------------------
// materialize
// ---------------------------------------------------------------------------

/// `receivables.open_item.materialize` — converges the issued document's
/// receivable side effects idempotently: INVOICE → open item,
/// CREDIT_NOTE → settlement source. `invoice:issue`.
pub async fn materialize_open_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MaterializeSpec,
) -> Result<Execution, ReceivableError> {
    require(ctx, capability::INVOICE_ISSUE)?;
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
                .map_err(ReceivableError::into_command)?;
            let mut result = serde_json::json!({
                "header_id": outcome.header_id.to_string(),
                "kind": outcome.kind.as_str(),
                "created": outcome.created,
            });
            let mut effects = Vec::new();
            let mut bids = vec![];
            if let Some(id) = outcome.open_item_id {
                result["open_item_id"] = id.to_string().into();
                bids.push(bid("AR_OPEN_ITEM", id));
                effects.push(effect(
                    EFFECT_OPEN_ITEM,
                    "open-item:0".into(),
                    None,
                    Some(id.to_string()),
                ));
            }
            if let Some(id) = outcome.settlement_id {
                result["settlement_id"] = id.to_string().into();
                bids.push(bid("AR_SETTLEMENT", id));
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
    .map_err(ReceivableError::from)
}

// ---------------------------------------------------------------------------
// apply
// ---------------------------------------------------------------------------

/// `receivables.allocation.apply` — allocate a settlement's residual onto
/// open items under the claim locks. `payment:record` for receipts;
/// `invoice:correct` for credit-note applications.
pub async fn apply_allocation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ApplySpec,
) -> Result<Execution, ReceivableError> {
    match &spec.source {
        SettlementSourceSpec::Receipt { .. } => require(ctx, capability::PAYMENT_RECORD)?,
        SettlementSourceSpec::CreditNote { .. } => require(ctx, capability::INVOICE_CORRECT)?,
    }
    let payload = match &spec.source {
        SettlementSourceSpec::Receipt {
            source_ref,
            declared_total,
            accounting_date,
        } => serde_json::json!({
            "source": {
                "kind": "RECEIPT",
                "source_ref": source_ref,
                "declared_total": crate::render::format_money(declared_total),
                "accounting_date": accounting_date.to_db_string(),
            },
            "targets": spec.targets.iter().map(|t| serde_json::json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": crate::render::format_money(&t.amount),
            })).collect::<Vec<_>>(),
        }),
        SettlementSourceSpec::CreditNote { credit_header_id } => serde_json::json!({
            "source": { "kind": "CREDIT_NOTE", "credit_header_id": credit_header_id.to_string() },
            "targets": spec.targets.iter().map(|t| serde_json::json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": crate::render::format_money(&t.amount),
            })).collect::<Vec<_>>(),
        }),
    };
    // Receipt-sourced applies can post the advance→control reclass when
    // the settlement is parked cash — the UoW needs the settlement's book
    // before it can take its period guard in contract order. A settlement
    // that does not exist yet (lazy create) can never be payment-backed.
    let posting = match &spec.source {
        SettlementSourceSpec::Receipt {
            source_ref,
            accounting_date,
            ..
        } => settlement_book(registry, ctx, SettlementKind::Receipt, source_ref)
            .await?
            .map(|book_id| PostingScope {
                accounting_date: *accounting_date,
                book_ids: vec![book_id],
            }),
        SettlementSourceSpec::CreditNote { .. } => None,
    };
    let env = envelope(ctx, OP_APPLY, idempotency_key, payload, None, posting);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = allocations::apply(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ReceivableError::into_command)?;
            // Parked-cash reclass — the same journal leg
            // `payments.unapplied.apply` posts; `None` for settlements
            // that never carried a payment record (lazy receipts,
            // credit-note documents — nothing was parked to reclass).
            let applied = outcome
                .allocations
                .iter()
                .fold(Decimal::ZERO, |acc, a| acc + a.amount);
            let leg = match &spec.source {
                SettlementSourceSpec::Receipt { accounting_date, .. } => {
                    settlement_payments::reclass_apply_for_settlement(
                        tx,
                        &inv,
                        SettlementSide::Ar,
                        &outcome.settlement_id,
                        applied,
                        &outcome.residual,
                        accounting_date,
                    )
                    .await
                    .map_err(crate::finance::settlements::error::SettlementError::into_command)?
                }
                SettlementSourceSpec::CreditNote { .. } => None,
            };
            let mut effects = vec![effect(
                EFFECT_SETTLEMENT,
                "settlement:0".into(),
                None,
                Some(outcome.settlement_id.to_string()),
            )];
            let mut bids = vec![bid("AR_SETTLEMENT", outcome.settlement_id)];
            for (i, a) in outcome.allocations.iter().enumerate() {
                effects.push(effect(
                    EFFECT_ALLOCATION,
                    format!("allocation:{i}"),
                    None,
                    Some(a.allocation_id.to_string()),
                ));
                bids.push(bid("AR_ALLOCATION", a.allocation_id));
                bids.push(bid("AR_OPEN_ITEM", a.open_item_id));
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
                    "payment_id": opt_s(leg.as_ref().map(|l| l.payment_id.to_string())),
                    "journal_id": opt_s(leg.as_ref().map(|l| l.journal_id.to_string())),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ReceivableError::from)
}

// ---------------------------------------------------------------------------
// reverse
// ---------------------------------------------------------------------------

/// `receivables.allocation.reverse` — undoes one APPLY event; write-off
/// reversals post the mirrored journal in the same commit.
/// `payment:reconcile`.
pub async fn reverse_allocation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReverseSpec,
) -> Result<Execution, ReceivableError> {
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
                .map_err(ReceivableError::into_command)?;
            // Mirror the apply-side reclass: parked cash moves back to
            // advance when the allocation consumed a payment-backed
            // settlement (`payments.allocation.reverse` semantics).
            let leg = settlement_payments::reclass_reverse_for_settlement(
                tx,
                &inv,
                SettlementSide::Ar,
                &outcome.allocation_id,
                &outcome.settlement_id,
                outcome.amount,
                &outcome.settlement_residual,
                &spec.book_id,
                &spec.accounting_date,
            )
            .await
            .map_err(crate::finance::settlements::error::SettlementError::into_command)?;
            let mut effects = vec![effect(
                EFFECT_ALLOCATION,
                "reversal:0".into(),
                None,
                Some(outcome.reversal_id.to_string()),
            )];
            let mut bids = vec![
                bid("AR_ALLOCATION", outcome.reversal_id),
                bid("AR_OPEN_ITEM", outcome.open_item_id),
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
                    "item_open_amount": money(&outcome.item_open_amount),
                    "item_lifecycle": outcome.item_lifecycle.as_str(),
                    "settlement_residual": money(&outcome.settlement_residual),
                    "reversal_journal_id": opt_s(outcome.reversal_journal_id.map(|j| j.to_string())),
                    "payment_id": opt_s(leg.as_ref().map(|l| l.payment_id.to_string())),
                    "journal_id": opt_s(leg.as_ref().map(|l| l.journal_id.to_string())),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ReceivableError::from)
}

// ---------------------------------------------------------------------------
// write-off
// ---------------------------------------------------------------------------

/// `receivables.open_item.write_off` — full-residual write-off posting
/// `DR expense-default / CR AR control`. `journal:adjust`.
pub async fn write_off(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: WriteOffSpec,
) -> Result<Execution, ReceivableError> {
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
                .map_err(ReceivableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "open_item_id": outcome.open_item_id.to_string(),
                    "settlement_id": outcome.settlement_id.to_string(),
                    "allocation_id": outcome.allocation_id.to_string(),
                    "journal_id": outcome.journal_id.to_string(),
                    "journal_number": outcome.journal_number,
                    "written_off_amount": money(&outcome.written_off_amount),
                    "lifecycle": "WRITTEN_OFF",
                }),
                vec![
                    bid("AR_OPEN_ITEM", outcome.open_item_id),
                    bid("AR_SETTLEMENT", outcome.settlement_id),
                    bid("AR_ALLOCATION", outcome.allocation_id),
                ],
                vec![
                    effect(
                        EFFECT_JOURNAL,
                        "journal:0".into(),
                        Some(spec.book_id),
                        Some(outcome.journal_id.to_string()),
                    ),
                    effect(
                        EFFECT_ALLOCATION,
                        "allocation:0".into(),
                        None,
                        Some(outcome.allocation_id.to_string()),
                    ),
                    effect(
                        EFFECT_SETTLEMENT,
                        "settlement:0".into(),
                        None,
                        Some(outcome.settlement_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(ReceivableError::from)
}

// ---------------------------------------------------------------------------
// dispute / resolve / promise / close
// ---------------------------------------------------------------------------

/// `receivables.open_item.dispute` — `payment:record`.
pub async fn dispute(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DisputeSpec,
) -> Result<Execution, ReceivableError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let env = envelope(
        ctx,
        OP_DISPUTE,
        idempotency_key,
        serde_json::json!({
            "open_item_id": spec.open_item_id.to_string(),
            "reason": spec.reason,
            "due_at": spec.due_at.map(|t| t.to_rfc3339()),
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = lifecycle::dispute(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ReceivableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "open_item_id": outcome.open_item_id.to_string(),
                    "work_item_id": outcome.work_item_id.to_string(),
                    "work_item_created": outcome.work_item_created,
                    "dispute_state": "DISPUTED",
                }),
                vec![
                    bid("AR_OPEN_ITEM", outcome.open_item_id),
                    bid("WORK_ITEM", outcome.work_item_id),
                ],
                vec![
                    effect(
                        EFFECT_WORK_ITEM,
                        "work-item:0".into(),
                        None,
                        Some(outcome.work_item_id.to_string()),
                    ),
                    effect(
                        EFFECT_OPEN_ITEM,
                        "open-item:0".into(),
                        None,
                        Some(outcome.open_item_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(ReceivableError::from)
}

/// `receivables.open_item.resolve_dispute` — `payment:record`.
pub async fn resolve_dispute(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ResolveDisputeSpec,
) -> Result<Execution, ReceivableError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    lifecycle_command(
        registry,
        ctx,
        idempotency_key,
        OP_RESOLVE_DISPUTE,
        serde_json::json!({
            "open_item_id": spec.open_item_id.to_string(),
            "resolution": spec.resolution,
        }),
        move |tx, inv| {
            Box::pin(async move {
                lifecycle::resolve_dispute(tx, &inv.context, &inv, &spec)
                    .await
                    .map_err(ReceivableError::into_command)
            })
        },
    )
    .await
}

/// `receivables.open_item.promise` — `payment:record`.
pub async fn promise(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PromiseSpec,
) -> Result<Execution, ReceivableError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    lifecycle_command(
        registry,
        ctx,
        idempotency_key,
        OP_PROMISE,
        serde_json::json!({
            "open_item_id": spec.open_item_id.to_string(),
            "promised_date": spec.promised_date.to_db_string(),
            "note": spec.note,
        }),
        move |tx, inv| {
            Box::pin(async move {
                lifecycle::promise(tx, &inv.context, &inv, &spec)
                    .await
                    .map_err(ReceivableError::into_command)
            })
        },
    )
    .await
}

/// `receivables.open_item.close` — `payment:record`.
pub async fn close(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CloseSpec,
) -> Result<Execution, ReceivableError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    lifecycle_command(
        registry,
        ctx,
        idempotency_key,
        OP_CLOSE,
        serde_json::json!({
            "open_item_id": spec.open_item_id.to_string(),
            "reason": spec.reason,
        }),
        move |tx, inv| {
            Box::pin(async move {
                lifecycle::close(tx, &inv.context, &inv, &spec)
                    .await
                    .map_err(ReceivableError::into_command)
            })
        },
    )
    .await
}

/// Shared wrapper for the simple lifecycle commands returning
/// `LifecycleOutcome`.
async fn lifecycle_command<F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    operation: &str,
    payload: serde_json::Value,
    handler: F,
) -> Result<Execution, ReceivableError>
where
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
            uow::Invocation,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<
                            lifecycle::LifecycleOutcome,
                            crate::finance::commands::error::CommandError,
                        >,
                    > + Send
                    + 'c,
            >,
        >,
{
    let env = envelope(ctx, operation, idempotency_key, payload, None, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = handler(tx, inv).await?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "open_item_id": outcome.open_item_id.to_string(),
                    "lifecycle": outcome.lifecycle.as_str(),
                    "dispute_state": outcome.dispute_state.as_str(),
                }),
                vec![bid("AR_OPEN_ITEM", outcome.open_item_id)],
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
    .map_err(ReceivableError::from)
}

// ---------------------------------------------------------------------------
// quote conversion
// ---------------------------------------------------------------------------

/// `receivables.quote.convert` — drafts one invoice from an issued
/// quote; bounded to one conversion per quote. `invoice:draft`.
pub async fn convert_quote(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ConvertQuoteSpec,
) -> Result<Execution, ReceivableError> {
    require(ctx, capability::INVOICE_DRAFT)?;
    let env = envelope(
        ctx,
        OP_CONVERT_QUOTE,
        idempotency_key,
        serde_json::json!({ "quote_header_id": spec.quote_header_id.to_string() }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = conversions::convert_quote(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ReceivableError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "conversion_id": outcome.conversion_id.to_string(),
                    "quote_header_id": outcome.quote_header_id.to_string(),
                    "invoice_header_id": outcome.invoice_header_id.to_string(),
                    "created": outcome.created,
                }),
                vec![
                    bid("AR_DOCUMENT_CONVERSION", outcome.conversion_id),
                    bid("COMMERCIAL_DOCUMENT", outcome.invoice_header_id),
                ],
                vec![
                    effect(
                        EFFECT_CONVERSION,
                        "conversion:0".into(),
                        None,
                        Some(outcome.conversion_id.to_string()),
                    ),
                    effect(
                        "COMMERCIAL_DOCUMENT",
                        "invoice:0".into(),
                        None,
                        Some(outcome.invoice_header_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(ReceivableError::from)
}

// ---------------------------------------------------------------------------
// Reads — `with_tenant_connection` + `verify_execution_binding`, read cap
// `party:read`. Detail/list APIs per §25 C03.
// ---------------------------------------------------------------------------

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, ReceivableError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, ReceivableError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(ReceivableError::from)?;
            f(tx).await
        })
    })
    .await
}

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
) -> Result<Option<Uuid>, ReceivableError> {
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

/// The detail view the controller's GET renders — the item plus its full
/// allocation event stream and lifecycle journal.
#[derive(Debug)]
pub struct OpenItemDetail {
    pub item: OpenItem,
    pub allocations: Vec<AllocationEvent>,
    pub events: Vec<OpenItemEvent>,
}

/// `receivables.open_item.get` — detail read.
pub async fn get_open_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    open_item_id: Uuid,
) -> Result<Option<OpenItemDetail>, ReceivableError> {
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

/// `receivables.open_item.get_by_document` — resolve by origin header.
pub async fn get_open_item_by_header(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    origin_header_id: Uuid,
) -> Result<Option<OpenItemDetail>, ReceivableError> {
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

/// `receivables.open_item.list` — filtered keyset read (due-date order).
pub async fn list_open_items(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    filter: rows::OpenItemFilter,
) -> Result<(Vec<OpenItem>, Option<String>), ReceivableError> {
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

/// `receivables.settlement.get` — the counterpart read (residual +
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
) -> Result<Option<SettlementDetail>, ReceivableError> {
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
