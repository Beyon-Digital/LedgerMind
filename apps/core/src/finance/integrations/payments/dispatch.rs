//! `psp.dispatch.submit` — dispatch a C05-approved payment intent through
//! the connector boundary. The intent stays the money record: this lane
//! owns the provider-facing `psp-submit:{intent}` external effect plus the
//! `provider_dispatches` lifecycle mirror.
//!
//! Order inside the command tx (handoff §11.3 lock contract):
//!   1. connection + intent FOR UPDATE (identity first — the connection
//!      is the server-owned tenant scope, never a payload field);
//!   2. capability/mode/activation gates — a LIVE connection requires
//!      `status='ACTIVE'` (only reachable through a consumed
//!      `psp.connection.activate` approval); the intent must be
//!      `APPROVED` with the connector mode matching the connection;
//!   3. verify the intent's bound approval, cancel its staged release
//!      effect, stage + claim `psp-submit:{intent}`, consume;
//!   4. connector call on claimed material — the LAST step, under the
//!      recorded lease;
//!   5. write the typed outcome: ACCEPTED / FAILED / parked
//!      OUTCOME_UNKNOWN. An ambiguous submit on a non-idempotent
//!      connector parks (never retries); idempotent connectors redrive
//!      under the same provider idempotency key.

use std::sync::Arc;

use chrono::Utc;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::Invocation;
use crate::finance::jobs::{effects, types::*, NewExternalEffect};
use crate::finance::settlements::rowutil;
use crate::finance::settlements::types as st;
use crate::finance::settlements::{rows as st_rows, IntentConnector, IntentLifecycle};
use crate::finance::workflow::{approval, workitem, NewWorkItem};

use super::connector::{PaymentConnector, SubmitOutcome, SubmitRequest};
use super::digest;
use super::error::ProviderError;
use super::rows;
use super::types::*;

/// The K04 provider-source namespace written to `payment_source_events`
/// on the settle path — the money-side dedupe backstop.
pub fn provider_source(provider: &str, connection_key: &str, event_id: &str) -> st::ProviderSource {
    st::ProviderSource {
        provider: format!("psp:{provider}"),
        source_event_id: format!("{connection_key}:{event_id}"),
    }
}

/// Stable provider idempotency key for an intent — `psp-pay:{intent}`.
/// The connector sees this verbatim on every attempt; a redrive carries
/// the same key so a real provider dedupes it.
pub fn provider_idempotency_key(intent_id: &Uuid) -> String {
    format!("psp-pay:{intent_id}")
}

/// What `dispatch::submit` hands the service wrapper — `denied_reason`
/// Some ⇒ the receipt is recorded DENIED with code `FORBIDDEN` (the lane
/// parks a WorkItem inside the same tx so the denial is actionable).
pub struct DispatchOutcome {
    pub result: serde_json::Value,
    pub dispatch_id: Option<Uuid>,
    pub effect_id: Option<Uuid>,
    pub payment_id: Option<Uuid>,
    pub work_item_id: Option<Uuid>,
    /// `Some(reason)` ⇒ recorded DENIED receipt (code FORBIDDEN).
    pub denied_reason: Option<String>,
}

impl DispatchOutcome {
    fn ok(result: serde_json::Value, dispatch_id: Option<Uuid>, effect_id: Option<Uuid>) -> Self {
        Self {
            result,
            dispatch_id,
            effect_id,
            payment_id: None,
            work_item_id: None,
            denied_reason: None,
        }
    }
    fn denied(reason: &str, result: serde_json::Value, work_item_id: Option<Uuid>) -> Self {
        Self {
            result,
            dispatch_id: None,
            effect_id: None,
            payment_id: None,
            work_item_id,
            denied_reason: Some(reason.to_string()),
        }
    }
}

fn lease_owner(command_id: Uuid) -> String {
    format!("psp-dispatch:{command_id}")
}

/// Fenced claim on the dispatch effect — single row, APPROVED only.
/// Mirrors the substrate's `effects::claim` lease columns so
/// `mark_submitted`/`confirm`/`fail`/`report_ambiguous` remain fenced by
/// the same fencing counter.
async fn claim_effect(
    tx: &DatabaseTransaction,
    effect_id: Uuid,
    owner: &str,
    lease_ms: i64,
) -> Result<Option<i64>, ProviderError> {
    let row = tx
        .query_one(rowutil::stmt(
            "UPDATE external_effects SET state = 'CLAIMED', lease_owner = $2, \
             fencing = fencing + 1, lease_expiry = NOW() + ($3 || 'ms')::interval, \
             updated_at = NOW() \
             WHERE effect_id = $1::uuid AND state = 'APPROVED' \
             RETURNING fencing::text AS fencing",
            vec![
                effect_id.to_string().into(),
                owner.into(),
                lease_ms.to_string().into(),
            ],
        ))
        .await
        .map_err(ProviderError::storage)?;
    match row {
        Some(r) => Ok(Some(
            rowutil::req_str(&r, "fencing")?
                .parse()
                .map_err(|_| ProviderError::dependency("decode:fencing"))?,
        )),
        None => Ok(None),
    }
}

/// Raw effect-state lookup (the enum's parse is `pub(crate)`; compare on
/// the canonical string).
async fn effect_state(tx: &DatabaseTransaction, effect_id: Uuid) -> Result<String, ProviderError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT state FROM external_effects WHERE effect_id = $1::uuid",
            vec![effect_id.to_string().into()],
        ))
        .await
        .map_err(ProviderError::storage)?;
    row.map(|r| rowutil::req_str(&r, "state"))
        .transpose()?
        .ok_or_else(|| ProviderError::not_found("external_effects", effect_id))
}

/// Park a dispatch-related WorkItem under the PAYABLES queue.
pub async fn park_dispatch_work_item(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    item_type: &str,
    reason: &str,
    dedupe: String,
    d: &DispatchRow,
    extra: serde_json::Value,
) -> Result<Uuid, ProviderError> {
    let (wi, _dup) = workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: item_type.to_string(),
            book_id: Some(d.book_id),
            source_kind: Some("provider_dispatches".to_string()),
            source_id: Some(d.dispatch_id.to_string()),
            source_version: Some(d.row_version),
            title_key: format!("workitem.{item_type}"),
            safe_parameters: json!({
                "dispatch_id": d.dispatch_id.to_string(),
                "intent_id": d.intent_id.to_string(),
                "connection_id": d.connection_id.to_string(),
                "state": d.state.as_str(),
                "detail": extra,
            }),
            reason_code: Some(reason.to_string()),
            priority: 80,
            due_at: None,
            queue: queue::PAYABLES.to_string(),
            available_actions: json!([
                "psp.dispatch.reconcile",
                "psp.dispatch.attest",
            ]),
            blocked_reasons: json!([]),
            evidence_refs: json!([]),
            required: false,
            dedupe_key: dedupe,
        },
    )
    .await
    .map_err(ProviderError::from)?;
    Ok(wi.work_item_id)
}

/// Resolve a connection by `(entity, connection_key)` — the dispatch
/// spec's ergonomic lookup. Ambiguity (same key under two providers) is a
/// config error, never a silent pick.
async fn connection_by_key_any(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    connection_key: &str,
) -> Result<Option<ConnectionRow>, ProviderError> {
    let found = tx
        .query_all(rowutil::stmt(
            "SELECT connection_id::text AS connection_id FROM provider_connections \
             WHERE entity_id = $1::uuid AND connection_key = $2",
            vec![entity_id.to_string().into(), connection_key.into()],
        ))
        .await
        .map_err(ProviderError::storage)?;
    if found.len() > 1 {
        return Err(ProviderError::forbidden("connection_key_ambiguous"));
    }
    match found.first() {
        Some(r) => {
            let id = rowutil::req_uuid(r, "connection_id")?;
            rows::get_connection_for_update(tx, id).await
        }
        None => Ok(None),
    }
}

/// `psp.dispatch.submit` handler.
pub async fn submit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &DispatchSpec,
    connector: &Arc<dyn PaymentConnector>,
) -> Result<DispatchOutcome, ProviderError> {
    let entity = ctx.entity_id();

    // The connection is the server-owned tenant↔provider mapping.
    let conn = connection_by_key_any(tx, entity, &spec.connection_key)
        .await?
        .ok_or_else(|| ProviderError::not_found("provider_connections", &spec.connection_key))?;
    let descriptor = connector.descriptor();
    if descriptor.provider_id != conn.provider {
        return Err(ProviderError::forbidden("connector_provider_mismatch"));
    }
    if !descriptor
        .supported_operations
        .iter()
        .any(|o| o == "payment.submit")
    {
        return Err(ProviderError::forbidden("connector_submit_unsupported"));
    }

    // Activation gate — §25 acceptance: live dispatch is DISABLED absent
    // a consumed activation approval. The WorkItem parks inside the
    // denied command's tx so the denial is actionable.
    if conn.status == ConnectionStatus::Disabled {
        return Err(ProviderError::forbidden("connection_disabled"));
    }
    if conn.mode == ConnectionMode::Live && conn.status != ConnectionStatus::Active {
        let wi = super::connections::activation_work_item(tx, ctx, &conn).await?;
        return Ok(DispatchOutcome::denied(
            "psp.activation_required",
            json!({
                "connection_id": conn.connection_id.to_string(),
                "status": conn.status.as_str(),
                "work_item_id": wi.to_string(),
            }),
            Some(wi),
        ));
    }
    if !descriptor.modes.iter().any(|m| m == conn.mode.as_str()) {
        return Err(ProviderError::forbidden("connector_mode_unsupported"));
    }

    // The intent — the money record this dispatch rides.
    let intent = st_rows::get_intent_for_update(tx, &spec.intent_id)
        .await?
        .filter(|i| i.entity_id == entity)
        .ok_or_else(|| ProviderError::not_found("payment_intents", spec.intent_id))?;
    if intent.lifecycle != IntentLifecycle::Approved {
        return Err(ProviderError::forbidden("intent_not_approved"));
    }
    let (approval_id, release_effect_id) = match (intent.approval_id, intent.effect_id) {
        (Some(a), Some(e)) => (a, e),
        _ => return Err(ProviderError::forbidden("intent_unbound")),
    };
    match (intent.connector, conn.mode) {
        (IntentConnector::Sandbox, ConnectionMode::Sandbox)
        | (IntentConnector::Live, ConnectionMode::Live) => {}
        _ => return Err(ProviderError::forbidden("connector_mode_mismatch")),
    }

    // Existing dispatch row → replay/redrive semantics — a settled or
    // in-flight leg never resubmits.
    if let Some(d) = rows::get_dispatch_by_intent(tx, entity, spec.intent_id).await? {
        return redrive(tx, ctx, inv, &conn, &d, connector).await;
    }

    // --- fresh dispatch ---------------------------------------------------
    // Verify the bound approval (same machinery as `payments.release`).
    let observed = crate::finance::workflow::ObservedFacts {
        source_version: None,
        beneficiary_revision: Some(intent.beneficiary_revision),
    };
    let approval_row = approval::verify_binding(
        tx,
        ctx,
        inv,
        &approval_id,
        &intent.intent_digest,
        &observed,
    )
    .await
    .map_err(ProviderError::from)?;

    // Cancel the staged release effect — this dispatch takes over the
    // intent's external authority, so nothing else can fire it.
    effects::request_cancel(tx, release_effect_id, "psp-dispatch")
        .await
        .map_err(ProviderError::from)?;

    // Stage the dispatch effect — the substrate claim record. The
    // execution key is stable (`psp-submit:{intent}`): a redrive lands on
    // the same row and never re-emits.
    let effect_id = effects::stage(
        tx,
        &NewExternalEffect {
            execution_key: format!("psp-submit:{}", intent.intent_id),
            connector: format!("psp:{}", conn.provider),
            operation: "payment.submit".to_string(),
            contract_version: CONTRACT_V1,
            entity_id: entity,
            command_id: Some(inv.command_id),
            command_effect_id: None,
            destination: json!({
                "provider": conn.provider,
                "connection_key": conn.connection_key,
                "mode": conn.mode.as_str(),
            }),
            payload: json!({
                "intent_id": intent.intent_id.to_string(),
                "provider_idempotency_key": provider_idempotency_key(&intent.intent_id),
                "amount": intent.total.to_string(),
                "currency": intent.currency,
                "beneficiary_id": intent.beneficiary_id.to_string(),
                "beneficiary_revision": intent.beneficiary_revision,
                "value_date": intent.value_date.to_db_string(),
            }),
            provider_idempotency_key: provider_idempotency_key(&intent.intent_id),
            idempotent: descriptor.idempotent_submit,
            approved: true,
            approval_ref: Some(approval_id.to_string()),
            max_attempts: 1,
            correlation_id: None,
        },
    )
    .await
    .map_err(ProviderError::from)?;

    // Consume AFTER stage — the approval is single-use and this command is
    // the one allowed to submit.
    approval::consume_binding(tx, ctx, inv, &approval_row)
        .await
        .map_err(ProviderError::from)?;

    let owner = lease_owner(inv.command_id);
    let lease_ms = 30_000i64;
    let fencing = match claim_effect(tx, effect_id, &owner, lease_ms).await? {
        Some(f) => f,
        None => return Err(ProviderError::retryable("effect_claim_contended")),
    };
    let lease = Lease {
        owner: owner.clone(),
        fencing,
        lease_ms,
    };

    // The connector call — the last step before writing the outcome.
    let req = submit_request(&intent);
    let outcome = connector.submit(&req).await;

    let base = DispatchRow {
        dispatch_id: digest::dispatch_id(&entity, &intent.intent_id),
        entity_id: entity,
        connection_id: conn.connection_id,
        intent_id: intent.intent_id,
        effect_id,
        provider: conn.provider.clone(),
        provider_idempotency_key: provider_idempotency_key(&intent.intent_id),
        provider_ref: None,
        amount: intent.total,
        currency: intent.currency.clone(),
        party_id: intent.party_id,
        beneficiary_id: intent.beneficiary_id,
        beneficiary_revision: intent.beneficiary_revision,
        funding_account_id: intent.funding_account_id,
        book_id: intent.book_id,
        value_date: intent.value_date,
        targets: intent.targets.clone(),
        state: DispatchState::Accepted,
        reconciliation: None,
        payment_id: None,
        lease_owner: Some(owner),
        fencing: Some(fencing),
        lease_ms: Some(lease_ms),
        submission_attempts: 1,
        created_command_id: inv.command_id,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        row_version: 0,
    };

    apply_submit_outcome(tx, ctx, base, &lease, outcome, true).await
}

fn submit_request(intent: &st::PaymentIntent) -> SubmitRequest {
    SubmitRequest {
        provider_idempotency_key: provider_idempotency_key(&intent.intent_id),
        dispatch_ref: format!("psp-submit:{}", intent.intent_id),
        intent_id: intent.intent_id.to_string(),
        amount: intent.total.to_string(),
        currency: intent.currency.clone(),
        beneficiary_id: intent.beneficiary_id.to_string(),
        beneficiary_revision: intent.beneficiary_revision,
        value_date: intent.value_date.to_db_string(),
    }
}

/// Write the typed submit outcome. `insert` on the fresh path inserts the
/// dispatch row; the redrive path reuses the stored row.
async fn apply_submit_outcome(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    mut d: DispatchRow,
    lease: &Lease,
    outcome: SubmitOutcome,
    insert: bool,
) -> Result<DispatchOutcome, ProviderError> {
    match outcome {
        SubmitOutcome::Accepted {
            provider_ref,
            deduplicated,
        } => {
            effects::mark_submitted(tx, d.effect_id, lease, &provider_ref)
                .await
                .map_err(ProviderError::from)?;
            d.provider_ref = Some(provider_ref.clone());
            d.state = DispatchState::Accepted;
            let d = if insert {
                rows::insert_dispatch(tx, &d).await?
            } else {
                rows::set_dispatch_lease(tx, &d, &lease.owner, lease.fencing, lease.lease_ms)
                    .await?
            };
            Ok(DispatchOutcome {
                result: json!({
                    "dispatch_id": d.dispatch_id.to_string(),
                    "intent_id": d.intent_id.to_string(),
                    "effect_id": d.effect_id.to_string(),
                    "state": d.state.as_str(),
                    "provider_ref": provider_ref,
                    "outcome": if deduplicated { "submitted_deduplicated" } else { "submitted" },
                }),
                dispatch_id: Some(d.dispatch_id),
                effect_id: Some(d.effect_id),
                payment_id: d.payment_id,
                work_item_id: None,
                denied_reason: None,
            })
        }
        SubmitOutcome::Rejected { code, reason } => {
            effects::fail(
                tx,
                d.effect_id,
                lease,
                &Failure {
                    class: FailureClass::Permanent,
                    code: code.clone(),
                    reason: reason.clone(),
                },
            )
            .await
            .map_err(ProviderError::from)?;
            d.state = DispatchState::Failed;
            let d = if insert {
                rows::insert_dispatch(tx, &d).await?
            } else {
                rows::transition_dispatch(tx, &d, DispatchState::Failed, None, 1).await?
            };
            let wi = park_dispatch_work_item(
                tx,
                ctx,
                "psp.dispatch.failed",
                "provider_rejected",
                digest::work_item_key::dispatch_failed(&d.dispatch_id),
                &d,
                json!({"provider_outcome": "rejected", "code": code, "reason": reason}),
            )
            .await?;
            Ok(DispatchOutcome {
                result: json!({
                    "dispatch_id": d.dispatch_id.to_string(),
                    "intent_id": d.intent_id.to_string(),
                    "effect_id": d.effect_id.to_string(),
                    "state": d.state.as_str(),
                    "outcome": "failed",
                    "work_item_id": wi.to_string(),
                }),
                dispatch_id: Some(d.dispatch_id),
                effect_id: Some(d.effect_id),
                payment_id: None,
                work_item_id: Some(wi),
                denied_reason: None,
            })
        }
        SubmitOutcome::Ambiguous => {
            // May-or-may-not-have-happened — §7.4 + §25: park as
            // outcome-unknown evidence; recovery reconciles by querying
            // the provider or by operator attestation. NEVER blind retry.
            let kind = effects::report_ambiguous(tx, d.effect_id, lease, None)
                .await
                .map_err(ProviderError::from)?;
            d.state = DispatchState::Submitted;
            match kind {
                FinalizeKind::Parked => {
                    // Non-idempotent connector → real OUTCOME_UNKNOWN.
                    d.reconciliation = Some(DispatchReconciliation::Parked);
                    d.lease_owner = None;
                    d.fencing = None;
                    d.lease_ms = None;
                    let d = if insert {
                        rows::insert_dispatch(tx, &d).await?
                    } else {
                        let d = rows::clear_dispatch_lease(tx, &d).await?;
                        rows::set_reconciliation(tx, &d, DispatchReconciliation::Parked)
                            .await?
                    };
                    let wi = park_dispatch_work_item(
                        tx,
                        ctx,
                        "psp.dispatch.outcome_unknown",
                        "submit_ambiguous",
                        digest::work_item_key::dispatch_outcome_unknown(&d.dispatch_id),
                        &d,
                        json!({"provider_outcome": "ambiguous"}),
                    )
                    .await?;
                    Ok(DispatchOutcome {
                        result: json!({
                            "dispatch_id": d.dispatch_id.to_string(),
                            "intent_id": d.intent_id.to_string(),
                            "effect_id": d.effect_id.to_string(),
                            "state": d.state.as_str(),
                            "reconciliation": "PARKED",
                            "outcome": "outcome_unknown",
                            "work_item_id": wi.to_string(),
                        }),
                        dispatch_id: Some(d.dispatch_id),
                        effect_id: Some(d.effect_id),
                        payment_id: None,
                        work_item_id: Some(wi),
                        denied_reason: None,
                    })
                }
                FinalizeKind::RetryScheduled => {
                    // Idempotent connector — the effect requeues APPROVED
                    // for a safe redrive under the same provider key.
                    d.lease_owner = None;
                    d.fencing = None;
                    d.lease_ms = None;
                    let d = if insert {
                        rows::insert_dispatch(tx, &d).await?
                    } else {
                        rows::clear_dispatch_lease(tx, &d).await?
                    };
                    Ok(DispatchOutcome::ok(
                        json!({
                            "dispatch_id": d.dispatch_id.to_string(),
                            "intent_id": d.intent_id.to_string(),
                            "effect_id": d.effect_id.to_string(),
                            "state": d.state.as_str(),
                            "outcome": "retry_scheduled",
                        }),
                        Some(d.dispatch_id),
                        Some(d.effect_id),
                    ))
                }
                other => Err(ProviderError::dependency(format!(
                    "unexpected_ambiguous_kind:{other:?}"
                ))),
            }
        }
    }
}

/// Re-dispatch / redrive on an existing dispatch row — parked rows
/// refuse (reconcile first); terminal rows answer idempotently; an
/// APPROVED effect re-claims and calls `submit` under the SAME provider
/// idempotency key (a real provider dedupes; the scripted fake records
/// `deduplicated:true`).
async fn redrive(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    conn: &ConnectionRow,
    d: &DispatchRow,
    connector: &Arc<dyn PaymentConnector>,
) -> Result<DispatchOutcome, ProviderError> {
    let _ = conn;
    if d.reconciliation == Some(DispatchReconciliation::Parked) {
        return Ok(DispatchOutcome::denied(
            "psp.reconcile_required",
            json!({
                "dispatch_id": d.dispatch_id.to_string(),
                "state": d.state.as_str(),
                "reconciliation": "PARKED",
            }),
            None,
        ));
    }
    if d.state.is_terminal() {
        return Ok(DispatchOutcome::ok(
            json!({
                "dispatch_id": d.dispatch_id.to_string(),
                "intent_id": d.intent_id.to_string(),
                "effect_id": d.effect_id.to_string(),
                "state": d.state.as_str(),
                "provider_ref": d.provider_ref,
                "outcome": "already_terminal",
            }),
            Some(d.dispatch_id),
            Some(d.effect_id),
        ));
    }
    let st = effect_state(tx, d.effect_id).await?;
    if st != EffectState::Approved.as_str() {
        // In-flight (CLAIMED/SUBMITTED/OUTCOME_UNKNOWN under another
        // owner) — never double-submits.
        return Ok(DispatchOutcome::ok(
            json!({
                "dispatch_id": d.dispatch_id.to_string(),
                "state": d.state.as_str(),
                "effect_state": st,
                "outcome": "in_flight",
            }),
            Some(d.dispatch_id),
            Some(d.effect_id),
        ));
    }
    if !connector.descriptor().idempotent_submit {
        // A non-idempotent dispatch never gets a second submit call —
        // its ambiguity path goes through reconcile/attest instead.
        return Ok(DispatchOutcome::denied(
            "psp.connector_not_idempotent",
            json!({"dispatch_id": d.dispatch_id.to_string(), "state": d.state.as_str()}),
            None,
        ));
    }
    let owner = lease_owner(inv.command_id);
    let lease_ms = 30_000i64;
    let fencing = match claim_effect(tx, d.effect_id, &owner, lease_ms).await? {
        Some(f) => f,
        None => {
            return Ok(DispatchOutcome::ok(
                json!({
                    "dispatch_id": d.dispatch_id.to_string(),
                    "state": d.state.as_str(),
                    "outcome": "in_flight",
                }),
                Some(d.dispatch_id),
                Some(d.effect_id),
            ))
        }
    };
    let lease = Lease {
        owner: owner.clone(),
        fencing,
        lease_ms,
    };
    let req = SubmitRequest {
        provider_idempotency_key: d.provider_idempotency_key.clone(),
        dispatch_ref: format!("psp-submit:{}", d.intent_id),
        intent_id: d.intent_id.to_string(),
        amount: d.amount.to_string(),
        currency: d.currency.clone(),
        beneficiary_id: d.beneficiary_id.to_string(),
        beneficiary_revision: d.beneficiary_revision,
        value_date: d.value_date.to_db_string(),
    };
    let outcome = connector.submit(&req).await;
    apply_submit_outcome(tx, ctx, d.clone(), &lease, outcome, false).await
}

/// Shared: rebuild the C05 `RecordSpec` from the dispatch's frozen
/// material — used by the settle path (webhook / reconcile / attest) so
/// the recorded payment exactly reflects the approved intent.
pub fn record_spec(d: &DispatchRow) -> Result<st::RecordSpec, ProviderError> {
    Ok(st::RecordSpec {
        source_ref: format!("intent:{}", d.intent_id),
        amount: d.amount,
        currency: d.currency.clone(),
        party_id: d.party_id,
        book_id: d.book_id,
        funding_account_id: d.funding_account_id,
        accounting_date: d.value_date,
        channel: st::PaymentChannel::Provider,
        evidence_id: None,
        provider_source: None,
        beneficiary_id: Some(d.beneficiary_id),
        targets: decode_targets(&d.targets)?,
    })
}

/// `PaymentTarget` has no serde derive (the module stays serde-free) —
/// decode the stored `[{open_item_id, amount}]` array manually.
fn decode_targets(v: &serde_json::Value) -> Result<Vec<st::PaymentTarget>, ProviderError> {
    let items = v
        .as_array()
        .ok_or_else(|| ProviderError::dependency("decode:targets_array"))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let id_str = item["open_item_id"]
            .as_str()
            .ok_or_else(|| ProviderError::dependency("decode:target_id"))?;
        let amount_str = item["amount"]
            .as_str()
            .ok_or_else(|| ProviderError::dependency("decode:target_amount"))?;
        out.push(st::PaymentTarget {
            open_item_id: id_str
                .parse::<Uuid>()
                .map_err(|_| ProviderError::dependency("decode:target_id"))?,
            amount: amount_str
                .parse()
                .map_err(|_| ProviderError::dependency("decode:target_amount"))?,
        });
    }
    Ok(out)
}
