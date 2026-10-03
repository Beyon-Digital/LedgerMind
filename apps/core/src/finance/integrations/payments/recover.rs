//! `psp.dispatch.reconcile` + `psp.dispatch.attest` — the OUTCOME_UNKNOWN
//! recovery contract (§7.4/§25). A parked dispatch resolves EXACTLY
//! ONCE:
//!
//! - `reconcile` asks the provider (`connector.status`) for the
//!   dispatch's true outcome — never re-submits;
//! - `attest` accepts the operator's recorded attestation as the
//!   provider truth (the attestation lands as a `provider_events` row of
//!   origin `OPERATOR` — same audit surface, same transition path);
//! - both drive `effects::reconcile` (Confirmed/Failed) on the parked
//!   `psp-submit:{intent}` effect — fenced on `OUTCOME_UNKNOWN` so a
//!   second call cannot re-resolve — and book through the same settle
//!   path the webhook uses, so a late-arriving real webhook dedupes.
//!
//! A dispatch that is not PARKED is denied `psp.dispatch_not_parked` —
//! "reconciles once".

use std::sync::Arc;

use chrono::Utc;
use sea_orm::DatabaseTransaction;
use serde_json::json;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::Invocation;
use crate::finance::jobs::{effects, ReconcileAction};
use crate::finance::settlements::{payments as st_payments, types as st};
use crate::finance::workflow::{workitem, NewWorkItem};

use super::connector::{PaymentConnector, ProviderPaymentStatus};
use super::digest;
use super::error::ProviderError;
use super::rows;
use super::types::*;

pub struct RecoverOutcome {
    pub result: serde_json::Value,
    pub payment_id: Option<Uuid>,
    pub work_item_id: Option<Uuid>,
    /// `Some(reason)` ⇒ recorded DENIED receipt.
    pub denied_reason: Option<String>,
}

/// Parked dispatch gate — both recovery commands refuse a dispatch that
/// isn't OUTCOME_UNKNOWN-parked.
fn require_parked(d: &DispatchRow) -> Result<(), ProviderError> {
    if d.reconciliation != Some(DispatchReconciliation::Parked) {
        return Err(ProviderError::forbidden("psp.dispatch_not_parked"));
    }
    Ok(())
}

/// `psp.dispatch.reconcile` — query the provider for the parked
/// dispatch's real outcome.
pub async fn reconcile(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReconcileSpec,
    connector: &Arc<dyn PaymentConnector>,
) -> Result<RecoverOutcome, ProviderError> {
    let d = rows::get_dispatch_for_update(tx, spec.dispatch_id)
        .await?
        .filter(|d| d.entity_id == ctx.entity_id())
        .ok_or_else(|| ProviderError::not_found("provider_dispatches", spec.dispatch_id))?;
    require_parked(&d)?;
    let conn = rows::get_connection_for_update(tx, d.connection_id)
        .await?
        .filter(|c| c.entity_id == ctx.entity_id())
        .ok_or_else(|| ProviderError::dependency("dispatch_connection_missing"))?;

    let status = connector.status(&d.provider_idempotency_key).await;
    match status.status {
        ProviderPaymentStatus::Settled { settle_event_id } => {
            // Verify the provider's reported material against the frozen
            // dispatch — a mismatched "settled" is not trusted.
            if let (Some(a), Some(c)) = (&status.amount, &status.currency) {
                if a.parse::<rust_decimal::Decimal>().ok() != Some(d.amount)
                    || !c.eq_ignore_ascii_case(&d.currency)
                {
                    return Err(ProviderError::forbidden("psp.reconcile_material_mismatch"));
                }
            }
            let provider_ref = status
                .provider_ref
                .clone()
                .or(d.provider_ref.clone())
                .unwrap_or_else(|| settle_event_id.clone());
            let payment_id = finalize_settled(
                tx,
                ctx,
                inv,
                &conn,
                &d,
                &provider_ref,
                &settle_event_id,
            )
            .await?;
            Ok(RecoverOutcome {
                result: json!({
                    "dispatch_id": d.dispatch_id.to_string(),
                    "outcome": "confirmed",
                    "state": "SETTLED",
                    "payment_id": payment_id.to_string(),
                }),
                payment_id: Some(payment_id),
                work_item_id: None,
                denied_reason: None,
            })
        }
        ProviderPaymentStatus::Failed { code, reason } => {
            finalize_failed(
                tx,
                ctx,
                &d,
                &format!("psp-status:{}", d.provider_idempotency_key),
                code,
                reason,
            )
            .await
        }
        ProviderPaymentStatus::Pending | ProviderPaymentStatus::Submitted => {
            // Still in-flight at the provider — stays parked; the
            // operator retries reconcile later. Never re-submits.
            Ok(RecoverOutcome {
                result: json!({
                    "dispatch_id": d.dispatch_id.to_string(),
                    "outcome": "still_unknown",
                    "provider_status": format!("{:?}", status.status),
                    "reconciliation": "PARKED",
                }),
                payment_id: None,
                work_item_id: None,
                denied_reason: None,
            })
        }
        ProviderPaymentStatus::NotFound => {
            // The provider has no record — the dispatch never landed.
            // Honest resolution is attestation; surface it.
            let (wi, _dup) = workitem::create(
                tx,
                ctx,
                &NewWorkItem {
                    item_type: "psp.dispatch.outcome_unknown".to_string(),
                    book_id: Some(d.book_id),
                    source_kind: Some("provider_dispatches".to_string()),
                    source_id: Some(d.dispatch_id.to_string()),
                    source_version: Some(d.row_version),
                    title_key: "workitem.psp.dispatch.not_found".to_string(),
                    safe_parameters: json!({
                        "dispatch_id": d.dispatch_id.to_string(),
                        "provider_idempotency_key": d.provider_idempotency_key,
                    }),
                    reason_code: Some("provider_not_found".to_string()),
                    priority: 90,
                    due_at: None,
                    queue: queue::PAYABLES.to_string(),
                    available_actions: json!(["psp.dispatch.attest"]),
                    blocked_reasons: json!([]),
                    evidence_refs: json!([]),
                    required: false,
                    dedupe_key: format!(
                        "psp-dispatch-not-found:{}",
                        d.dispatch_id
                    ),
                },
            )
            .await
            .map_err(ProviderError::from)?;
            Ok(RecoverOutcome {
                result: json!({
                    "dispatch_id": d.dispatch_id.to_string(),
                    "outcome": "provider_not_found",
                    "work_item_id": wi.work_item_id.to_string(),
                    "reconciliation": "PARKED",
                }),
                payment_id: None,
                work_item_id: Some(wi.work_item_id),
                denied_reason: None,
            })
        }
    }
}

/// `psp.dispatch.attest` — operator attestation, recorded as an
/// `OPERATOR`-origin provider event, then the same settle/fail path.
pub async fn attest(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &AttestSpec,
) -> Result<RecoverOutcome, ProviderError> {
    let d = rows::get_dispatch_for_update(tx, spec.dispatch_id)
        .await?
        .filter(|d| d.entity_id == ctx.entity_id())
        .ok_or_else(|| ProviderError::not_found("provider_dispatches", spec.dispatch_id))?;
    require_parked(&d)?;
    let conn = rows::get_connection_for_update(tx, d.connection_id)
        .await?
        .filter(|c| c.entity_id == ctx.entity_id())
        .ok_or_else(|| ProviderError::dependency("dispatch_connection_missing"))?;

    // The attestation lands in `provider_events` — same audit surface,
    // origin `OPERATOR`. Its event id derives from the attestation ref.
    let (kind, provider_ref, event_id) = match &spec.outcome {
        AttestedOutcome::Settled {
            provider_ref,
            settle_event_id,
        } => (
            ProviderEventKind::Settled,
            Some(provider_ref.clone()),
            settle_event_id.clone(),
        ),
        AttestedOutcome::Failed { code, .. } => (
            ProviderEventKind::Failed,
            d.provider_ref.clone(),
            format!("attest-{}-{}", code, spec.attestation_ref),
        ),
    };
    let (code_reason, amount, currency) = match &spec.outcome {
        AttestedOutcome::Settled { .. } => (None, Some(d.amount), Some(d.currency.clone())),
        AttestedOutcome::Failed { code, reason } => {
            (Some(format!("{code}:{reason}")), Some(d.amount), Some(d.currency.clone()))
        }
    };
    let ev = ProviderEventRow {
        provider_event_row_id: digest::provider_event_row_id(
            &ctx.entity_id(),
            &conn.connection_id,
            &format!("attest:{}", event_id),
        ),
        entity_id: ctx.entity_id(),
        connection_id: conn.connection_id,
        dispatch_id: Some(d.dispatch_id),
        provider_event_id: format!("attest:{}", event_id),
        kind,
        provider_ref: provider_ref.clone(),
        amount,
        currency,
        event_source: "OPERATOR".to_string(),
        occurred_at: Utc::now(),
        applied: EventApply::Applied,
        payment_id: None,
        work_item_id: None,
        raw: json!({
            "attestation_ref": spec.attestation_ref,
            "outcome": kind.as_str(),
            "provider_ref": provider_ref,
            "code_reason": code_reason,
        }),
        received_command_id: inv.command_id,
        received_at: Utc::now(),
    };
    rows::insert_event(tx, &ev)
        .await?
        .ok_or_else(|| ProviderError::idempotency_conflict("attestation_event_exists"))?;

    match spec.outcome {
        AttestedOutcome::Settled { ref provider_ref, ref settle_event_id } => {
            let payment_id = finalize_settled(
                tx,
                ctx,
                inv,
                &conn,
                &d,
                provider_ref,
                settle_event_id,
            )
            .await?;
            Ok(RecoverOutcome {
                result: json!({
                    "dispatch_id": d.dispatch_id.to_string(),
                    "outcome": "attested_settled",
                    "state": "SETTLED",
                    "payment_id": payment_id.to_string(),
                    "attestation_ref": spec.attestation_ref,
                }),
                payment_id: Some(payment_id),
                work_item_id: None,
                denied_reason: None,
            })
        }
        AttestedOutcome::Failed { ref code, ref reason } => {
            finalize_failed(
                tx,
                ctx,
                &d,
                &format!("attest:{}", spec.attestation_ref),
                code.clone(),
                reason.clone(),
            )
            .await
            .map(|mut o| {
                o.result["attestation_ref"] = json!(spec.attestation_ref);
                o
            })
        }
    }
}

/// Shared settle resolution — confirm the parked effect via
/// `effects::reconcile`, book the payment through the provider-source
/// claim, mark dispatch SETTLED + RECONCILED.
async fn finalize_settled(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    conn: &ConnectionRow,
    d: &DispatchRow,
    provider_ref: &str,
    settle_event_id: &str,
) -> Result<Uuid, ProviderError> {
    effects::reconcile(
        tx,
        d.effect_id,
        ReconcileAction::Confirmed,
        &format!("psp-resolve:{settle_event_id}"),
    )
    .await
    .map_err(ProviderError::from)?;
    let mut spec = super::dispatch::record_spec(d)?;
    spec.provider_source = Some(super::dispatch::provider_source(
        &conn.provider,
        &conn.connection_key,
        settle_event_id,
    ));
    let outcome = st_payments::record(tx, ctx, inv, st::PaymentKind::Payment, &spec)
        .await
        .map_err(ProviderError::from)?;
    let payment_id = outcome.payment_id;
    tx_execute_link(tx, d, payment_id).await?;
    let d2 = rows::transition_dispatch(tx, d, DispatchState::Settled, Some(payment_id), 1).await?;
    let _ = rows::set_reconciliation(tx, &d2, DispatchReconciliation::Reconciled).await?;
    let _ = provider_ref;
    Ok(payment_id)
}

/// Shared fail resolution — `effects::reconcile(Failed)` on the parked
/// effect, dispatch → FAILED + RECONCILED, failure WorkItem parked.
async fn finalize_failed(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    d: &DispatchRow,
    resolution_ref: &str,
    code: String,
    reason: String,
) -> Result<RecoverOutcome, ProviderError> {
    effects::reconcile(tx, d.effect_id, ReconcileAction::Failed, resolution_ref)
        .await
        .map_err(ProviderError::from)?;
    let d2 = rows::transition_dispatch(tx, d, DispatchState::Failed, None, 1).await?;
    let d3 = rows::set_reconciliation(tx, &d2, DispatchReconciliation::Reconciled).await?;
    let (wi, _dup) = workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: "psp.dispatch.failed".to_string(),
            book_id: Some(d.book_id),
            source_kind: Some("provider_dispatches".to_string()),
            source_id: Some(d.dispatch_id.to_string()),
            source_version: Some(d3.row_version),
            title_key: "workitem.psp.dispatch.failed".to_string(),
            safe_parameters: json!({
                "dispatch_id": d.dispatch_id.to_string(),
                "code": code,
                "reason": reason,
                "resolution_ref": resolution_ref,
            }),
            reason_code: Some("provider_failed".to_string()),
            priority: 90,
            due_at: None,
            queue: queue::PAYABLES.to_string(),
            available_actions: json!([]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required: false,
            dedupe_key: digest::work_item_key::dispatch_failed(&d.dispatch_id),
        },
    )
    .await
    .map_err(ProviderError::from)?;
    Ok(RecoverOutcome {
        result: json!({
            "dispatch_id": d.dispatch_id.to_string(),
            "outcome": "attested_failed",
            "state": "FAILED",
            "work_item_id": wi.work_item_id.to_string(),
        }),
        payment_id: None,
        work_item_id: Some(wi.work_item_id),
        denied_reason: None,
    })
}

/// Stamp `payment_records.intent_id` + move the intent lifecycle — same
/// tx as the booking (mirrors the webhook settle path).
async fn tx_execute_link(
    tx: &DatabaseTransaction,
    d: &DispatchRow,
    payment_id: Uuid,
) -> Result<(), ProviderError> {
    use crate::finance::settlements::rowutil;
    use sea_orm::ConnectionTrait;
    tx.execute(rowutil::stmt(
        "UPDATE payment_records SET intent_id = $2::uuid, updated_at = NOW(), \
         row_version = row_version + 1 \
         WHERE payment_id = $1::uuid",
        vec![payment_id.to_string().into(), d.intent_id.to_string().into()],
    ))
    .await
    .map_err(ProviderError::storage)?;
    let intent = crate::finance::settlements::rows::get_intent_for_update(tx, &d.intent_id)
        .await?
        .ok_or_else(|| ProviderError::dependency("intent_vanished"))?;
    crate::finance::settlements::rows::update_intent_state(
        tx,
        &intent,
        crate::finance::settlements::IntentLifecycle::ReleasedSandbox,
        None,
        None,
        Some(payment_id),
    )
    .await
    .map_err(ProviderError::from)?;
    Ok(())
}
