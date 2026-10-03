//! The command surface of `finance::fx` — every write is a typed command
//! through `uow::execute` (receipt + effects + audit in the same tx).
//! Commands that post a journal declare `envelope.posting` so the UoW
//! takes period guards in contract order before the handler runs.
//!
//! Capability mapping (the fixed §8.1 vocabulary):
//! - `fx.rates.publish` → `policy:manage` (feed operators)
//! - `fx.rates.manual` → `journal:adjust` (the approver recorded = the
//!   command principal — provenance on the version row)
//! - `fx.receipt.record` / `fx.payment.record` / `fx.unapplied.apply`
//!   → `payment:record`
//! - `fx.allocation.reverse` → `payment:reconcile`
//! - `fx.revaluation.run` / `fx.revaluation.reverse` → `journal:adjust`
//! - reads → `party:read`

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

use super::error::FxError;
use super::types::*;
use super::{rates, revaluation, rows, settlement};

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), FxError> {
    if !ctx.has_capability(cap) {
        return Err(FxError::forbidden(format!("capability:{cap}")));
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
        contract_version: CONTRACT_V1,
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

fn posting_scope(book_id: Uuid, accounting_date: AccountingDate) -> Option<PostingScope> {
    Some(PostingScope {
        accounting_date,
        book_ids: vec![book_id],
    })
}

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, FxError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c sea_orm::DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, FxError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route())
        .await
        .map_err(FxError::from)?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(FxError::from)?;
            f(tx).await
        })
    })
    .await
}

fn fx_effects(o: &settlement::FxOutcome, book: Uuid) -> (Vec<BusinessId>, Vec<NewEffect>) {
    let mut bids = Vec::new();
    let mut effects = Vec::new();
    if let Some(p) = o.payment_id {
        bids.push(bid(effect::PAYMENT, p));
        effects.push(effect(
            effect::PAYMENT,
            "payment:0".into(),
            Some(book),
            Some(p.to_string()),
        ));
    }
    if let Some(s) = o.settlement_id {
        bids.push(bid(effect::SETTLEMENT_SOURCE, s));
        effects.push(effect(
            effect::SETTLEMENT_SOURCE,
            "settlement:0".into(),
            Some(book),
            Some(s.to_string()),
        ));
    }
    for (i, a) in o.allocation_ids.iter().enumerate() {
        bids.push(bid(effect::ALLOCATION, a));
        effects.push(effect(
            effect::ALLOCATION,
            format!("allocation:{i}"),
            Some(book),
            Some(a.to_string()),
        ));
    }
    for (i, c) in o.conversion_ids.iter().enumerate() {
        bids.push(bid(effect::CONVERSION, c));
        effects.push(effect(
            effect::CONVERSION,
            format!("conversion:{i}"),
            Some(book),
            Some(c.to_string()),
        ));
    }
    if let Some(j) = o.journal_id {
        bids.push(bid(effect::JOURNAL, j));
        effects.push(effect(
            effect::JOURNAL,
            "journal:0".into(),
            Some(book),
            Some(j.to_string()),
        ));
    }
    (bids, effects)
}

fn record_payload(kind: &str, spec: &FxRecordSpec) -> serde_json::Value {
    serde_json::json!({
        "kind": kind,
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
        "rate_version_id": spec.rate_version_id.map(|r| r.to_string()),
        "targets": spec.targets.iter().map(|t| serde_json::json!({
            "open_item_id": t.open_item_id.to_string(),
            "amount": format_money(&t.amount),
        })).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------
// fx.rates.publish / fx.rates.manual
// ---------------------------------------------------------------------------

/// `fx.rates.publish` — land a feed's rate version (append-only;
/// converges on identical material). `policy:manage`.
pub async fn publish_rates(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RatePublishSpec,
) -> Result<Execution, FxError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::RATES_PUBLISH,
        idempotency_key,
        serde_json::json!({
            "source_name": spec.source_name,
            "version_label": spec.version_label,
            "effective_date": spec.effective_date.to_db_string(),
            "line_count": spec.lines.len(),
            "note": spec.note,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = rates::publish(tx, &inv, &spec)
                .await
                .map_err(FxError::into_command)?;
            let mut bids = vec![bid(effect::RATE_VERSION, outcome.version.rate_version_id)];
            let mut effects = vec![effect(
                effect::RATE_VERSION,
                "rate-version:0".into(),
                None,
                Some(outcome.version.rate_version_id.to_string()),
            )];
            for (i, r) in outcome.rates.iter().enumerate() {
                bids.push(bid("FX_RATE", r.rate_id));
                effects.push(effect(
                    "FX_RATE",
                    format!("rate:{i}"),
                    None,
                    Some(r.rate_id.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(FxError::from)
}

/// `fx.rates.manual` — record an approved manual rate (single pair).
/// `journal:adjust`; the command principal becomes the version's
/// recorded approver.
pub async fn publish_manual_rate(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ManualRateSpec,
) -> Result<Execution, FxError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        command::RATES_MANUAL,
        idempotency_key,
        serde_json::json!({
            "version_label": spec.version_label,
            "base_currency": spec.base_currency,
            "quote_currency": spec.quote_currency,
            "rate": spec.rate.to_string(),
            "effective_date": spec.effective_date.to_db_string(),
            "note": spec.note,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = rates::publish_manual(tx, &inv, &spec)
                .await
                .map_err(FxError::into_command)?;
            let bids = vec![
                bid(effect::RATE_VERSION, outcome.version.rate_version_id),
                bid("FX_RATE", outcome.rates[0].rate_id),
            ];
            let effects = vec![
                effect(
                    effect::RATE_VERSION,
                    "rate-version:0".into(),
                    None,
                    Some(outcome.version.rate_version_id.to_string()),
                ),
                effect(
                    "FX_RATE",
                    "rate:0".into(),
                    None,
                    Some(outcome.rates[0].rate_id.to_string()),
                ),
            ];
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(FxError::from)
}

// ---------------------------------------------------------------------------
// fx.receipt.record / fx.payment.record
// ---------------------------------------------------------------------------

/// `fx.receipt.record` — book a non-functional customer money event and
/// allocate it through the locked path. `payment:record`.
pub async fn record_receipt(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: FxRecordSpec,
) -> Result<Execution, FxError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let book = spec.book_id;
    let date = spec.accounting_date;
    let env = envelope(
        ctx,
        command::RECEIPT_RECORD,
        idempotency_key,
        record_payload("RECEIPT", &spec),
        None,
        posting_scope(book, date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = settlement::record(
                tx,
                &inv.context,
                &inv,
                crate::finance::settlements::types::PaymentKind::Receipt,
                &spec,
            )
            .await
            .map_err(FxError::into_command)?;
            let (bids, effects) = fx_effects(&outcome, book);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(FxError::from)
}

/// `fx.payment.record` — book a non-functional vendor money-out event
/// and allocate it through the locked path. `payment:record`.
pub async fn record_payment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: FxRecordSpec,
) -> Result<Execution, FxError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let book = spec.book_id;
    let date = spec.accounting_date;
    let env = envelope(
        ctx,
        command::PAYMENT_RECORD,
        idempotency_key,
        record_payload("PAYMENT", &spec),
        None,
        posting_scope(book, date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = settlement::record(
                tx,
                &inv.context,
                &inv,
                crate::finance::settlements::types::PaymentKind::Payment,
                &spec,
            )
            .await
            .map_err(FxError::into_command)?;
            let (bids, effects) = fx_effects(&outcome, book);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(FxError::from)
}

/// `fx.unapplied.apply` — allocate a settlement's transaction-currency
/// residual at its recorded bound rate. `payment:record`.
pub async fn apply_unapplied(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: FxUnappliedSpec,
) -> Result<Execution, FxError> {
    require(ctx, capability::PAYMENT_RECORD)?;
    let book = spec.book_id;
    let date = spec.accounting_date;
    let env = envelope(
        ctx,
        command::UNAPPLIED_APPLY,
        idempotency_key,
        serde_json::json!({
            "payment_id": spec.payment_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "expected_version": spec.expected_version,
            "accounting_date": spec.accounting_date.to_db_string(),
            "targets": spec.targets.iter().map(|t| serde_json::json!({
                "open_item_id": t.open_item_id.to_string(),
                "amount": format_money(&t.amount),
            })).collect::<Vec<_>>(),
        }),
        None,
        posting_scope(book, date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = settlement::apply_unapplied(tx, &inv.context, &inv, &spec)
                .await
                .map_err(FxError::into_command)?;
            let (bids, effects) = fx_effects(&outcome, book);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(FxError::from)
}

/// `fx.allocation.reverse` — restore the item's carry and the
/// settlement's residual at the bound rate. `payment:reconcile`.
pub async fn reverse_allocation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: FxReverseSpec,
) -> Result<Execution, FxError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let book = spec.book_id;
    let date = spec.accounting_date;
    let env = envelope(
        ctx,
        command::ALLOCATION_REVERSE,
        idempotency_key,
        serde_json::json!({
            "allocation_id": spec.allocation_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
        }),
        None,
        posting_scope(book, date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = settlement::reverse(tx, &inv.context, &inv, &spec)
                .await
                .map_err(FxError::into_command)?;
            let (bids, effects) = fx_effects(&outcome, book);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(FxError::from)
}

// ---------------------------------------------------------------------------
// fx.revaluation.run / fx.revaluation.reverse
// ---------------------------------------------------------------------------

fn revaluation_effects(
    o: &revaluation::RevaluationOutcome,
    book: Uuid,
) -> (Vec<BusinessId>, Vec<NewEffect>) {
    let mut bids = vec![bid(effect::REVALUATION_RUN, o.run.revaluation_id)];
    let mut effects = vec![effect(
        effect::REVALUATION_RUN,
        "revaluation:0".into(),
        Some(book),
        Some(o.run.revaluation_id.to_string()),
    )];
    if let Some(j) = o.journal_id {
        bids.push(bid(effect::JOURNAL, j));
        effects.push(effect(
            effect::JOURNAL,
            "journal:0".into(),
            Some(book),
            Some(j.to_string()),
        ));
    }
    if let Some(j) = o.reversal_journal_id {
        bids.push(bid(effect::JOURNAL, j));
        effects.push(effect(
            effect::JOURNAL,
            "journal:reversal".into(),
            Some(book),
            Some(j.to_string()),
        ));
    }
    (bids, effects)
}

/// `fx.revaluation.run` — produce the versioned schedule at `as_of_date`
/// and post the adjustment journal. `journal:adjust`.
pub async fn run_revaluation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RevaluationSpec,
) -> Result<Execution, FxError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let book = spec.book_id;
    let date = spec.as_of_date;
    let env = envelope(
        ctx,
        command::REVALUATION_RUN,
        idempotency_key,
        serde_json::json!({
            "book_id": spec.book_id.to_string(),
            "as_of_date": spec.as_of_date.to_db_string(),
            "policy_version": spec.policy_version,
            "rate_version_id": spec.rate_version_id.map(|r| r.to_string()),
        }),
        None,
        posting_scope(book, date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = revaluation::run(tx, &inv, &spec)
                .await
                .map_err(FxError::into_command)?;
            let (bids, effects) = revaluation_effects(&outcome, book);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(FxError::from)
}

/// `fx.revaluation.reverse` — mirror the POSTED run at a new posting
/// date and flip its status. `journal:adjust`.
pub async fn reverse_revaluation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReversalSpec,
) -> Result<Execution, FxError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let book = spec.book_id;
    let date = spec.accounting_date;
    let env = envelope(
        ctx,
        command::REVALUATION_REVERSE,
        idempotency_key,
        serde_json::json!({
            "revaluation_id": spec.revaluation_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "accounting_date": spec.accounting_date.to_db_string(),
            "reason": spec.reason,
        }),
        None,
        posting_scope(book, date),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = revaluation::reverse(tx, &inv, &spec)
                .await
                .map_err(FxError::into_command)?;
            let (bids, effects) = revaluation_effects(&outcome, book);
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(FxError::from)
}

// ---------------------------------------------------------------------------
// Reads — `party:read` scope (money-plane data)
// ---------------------------------------------------------------------------

/// `fx.rates.get` — the stored rate version and its rows.
pub async fn get_rate_version(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    rate_version_id: Uuid,
) -> Result<Option<serde_json::Value>, FxError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let (v, rs) = with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let v = rows::get_version(tx, &rate_version_id).await?;
            let rs = rows::list_rates_in_version(tx, &rate_version_id).await?;
            Ok((v, rs))
        })
    })
    .await?;
    let Some(v) = v else {
        return Ok(None);
    };
    if v.entity_id != entity_id {
        return Ok(None);
    }
    Ok(Some(serde_json::json!({
        "rate_version_id": v.rate_version_id.to_string(),
        "source": v.source.as_str(),
        "source_name": v.source_name,
        "version_label": v.version_label,
        "effective_date": v.effective_date.to_db_string(),
        "approved_by_kind": v.approved_by_kind,
        "approved_by_id": v.approved_by_id.map(|u| u.to_string()),
        "rates": rs.iter().map(|r| serde_json::json!({
            "rate_id": r.rate_id.to_string(),
            "base": r.base_currency,
            "quote": r.quote_currency,
            "rate": r.rate.to_string(),
            "value_date": r.value_date.to_db_string(),
        })).collect::<Vec<_>>(),
    })))
}

/// `fx.revaluation.get` — a run plus its versioned schedule lines.
pub async fn get_revaluation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    revaluation_id: Uuid,
) -> Result<Option<serde_json::Value>, FxError> {
    require(ctx, capability::PARTY_READ)?;
    let entity_id = ctx.entity_id();
    let (r, lines) = with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let r = rows::get_run(tx, &revaluation_id).await?;
            let lines = rows::list_run_lines(tx, &revaluation_id).await?;
            Ok((r, lines))
        })
    })
    .await?;
    let Some(r) = r else {
        return Ok(None);
    };
    if r.entity_id != entity_id {
        return Ok(None);
    }
    Ok(Some(serde_json::json!({
        "revaluation_id": r.revaluation_id.to_string(),
        "book_id": r.book_id.to_string(),
        "policy_version": r.policy_version,
        "as_of_date": r.as_of_date.to_db_string(),
        "rate_version_id": r.rate_version_id.to_string(),
        "status": r.status.as_str(),
        "journal_id": r.journal_id.map(|j| j.to_string()),
        "reversal_journal_id": r.reversal_journal_id.map(|j| j.to_string()),
        "lines": lines.iter().map(|l| serde_json::json!({
            "line_id": l.line_id.to_string(),
            "side": l.side,
            "open_item_id": l.open_item_id.to_string(),
            "currency": l.currency,
            "transaction_open": format_money(&l.transaction_open),
            "prior_carry": format_money(&l.prior_carry),
            "revalued_carry": format_money(&l.revalued_carry),
            "adjustment": format_money(&l.adjustment),
            "rate_id": l.rate_id.to_string(),
        })).collect::<Vec<_>>(),
    })))
}
