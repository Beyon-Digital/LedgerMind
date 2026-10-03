//! `psp.webhook.receive` — the verified-webhook mapping (§7.4 normative):
//!
//!   1. resolve the connection `(entity, provider, connection_key)` —
//!      unregistered senders park a WorkItem and stop (never error
//!      loudly: a webhook caller gets no oracle);
//!   2. verify the `sha256-ts-v1` signature over the RAW request bytes +
//!      the freshness window — BEFORE the payload is trusted or parsed;
//!   3. record + claim the event in `inbox_messages` (the substrate's
//!      provider-message dedupe — a re-delivered or replayed event
//!      answers its stored receipt, never re-executes);
//!   4. normalize into a typed provider event, claim it in
//!      `provider_events` `(entity, connection, provider_event_id)`,
//!      resolve the dispatch by `provider_ref`, and apply the typed
//!      transition — settlement (`SETTLED`) books through
//!      `payments::record` with a `payment_source_events` claim so a
//!      replayed/out-of-order event cannot double-book;
//!   5. material check — the event's amount/currency must equal the
//!      dispatch's frozen intent material before it can move money;
//!   6. complete the inbox message (processed receipt) in the same tx.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::Invocation;
use crate::finance::jobs::{effects, inbox, NewInboxMessage, ReconcileAction};
use crate::finance::jobs::types::{Failure, FailureClass, Lease, RecordOutcome};
use crate::finance::settlements::rowutil;
use crate::finance::settlements::{payments as st_payments, types as st};
use crate::finance::workflow::{workitem, NewWorkItem};

use super::connector;
use super::digest;
use super::error::ProviderError;
use super::rows;
use super::types::*;

/// The handler the inbox rows point at — a fixed token.
pub const WEBHOOK_HANDLER: &str = "psp.webhook";

/// Webhook handler outcome — `denied`/`parked` kinds still commit (the
/// WorkItem or parked event row is the audit trail).
pub struct WebhookOutcome {
    pub result: serde_json::Value,
    pub payment_id: Option<Uuid>,
    pub work_item_id: Option<Uuid>,
    pub event_row_id: Option<Uuid>,
    /// `Some(reason)` ⇒ recorded DENIED receipt.
    pub denied_reason: Option<String>,
}

fn park_reason(title: &str, what: &str) -> String {
    format!("workitem.{title}.{what}")
}

/// Park an irregularity — WorkItem under the BANKING queue (§8.4 fixed
/// vocabulary).
async fn park(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    item_type: &str,
    reason: &str,
    dedupe: String,
    source_id: Option<String>,
    safe: serde_json::Value,
) -> Result<Uuid, ProviderError> {
    let (wi, _dup) = workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: item_type.to_string(),
            book_id: ctx.book_id(),
            source_kind: Some("provider_events".to_string()),
            source_id,
            source_version: None,
            title_key: park_reason("psp", item_type),
            safe_parameters: safe,
            reason_code: Some(reason.to_string()),
            priority: 75,
            due_at: None,
            queue: queue::BANKING.to_string(),
            available_actions: json!(["psp.dispatch.reconcile", "psp.dispatch.attest"]),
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

/// `psp.webhook.receive` handler.
pub async fn receive(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &WebhookSpec,
) -> Result<WebhookOutcome, ProviderError> {
    let entity = ctx.entity_id();

    // (1) Registration — the connection is the server-owned scope. The
    // payload is never consulted for tenant identity.
    let conn =
        rows::get_connection_by_key(tx, entity, &spec.provider, &spec.connection_key).await?;
    let conn = match conn {
        Some(c) => c,
        None => {
            let wi = park(
                tx,
                ctx,
                "psp.webhook.unregistered",
                "unknown_connection",
                digest::work_item_key::webhook_unregistered(
                    &spec.provider,
                    &spec.connection_key,
                    &spec.external_event_id,
                ),
                None,
                json!({
                    "provider": spec.provider,
                    "connection_key": spec.connection_key,
                    "external_event_id": spec.external_event_id,
                }),
            )
            .await?;
            return Ok(WebhookOutcome {
                result: json!({
                    "outcome": "parked_unregistered",
                    "provider": spec.provider,
                    "connection_key": spec.connection_key,
                    "external_event_id": spec.external_event_id,
                    "work_item_id": wi.to_string(),
                }),
                payment_id: None,
                work_item_id: Some(wi),
                event_row_id: None,
                denied_reason: None,
            });
        }
    };

    // (2) Verify — signature over the raw bytes + freshness window.
    //     Anything unverifiable parks; it never reaches a table that
    //     could move money.
    let now = Utc::now().timestamp();
    if let Err(why) = connector::verify_webhook(
        &conn.webhook_secret,
        spec.timestamp,
        &spec.raw,
        &spec.signature,
        conn.replay_window_secs,
        now,
    ) {
        let wi = park(
            tx,
            ctx,
            "psp.webhook.unverifiable",
            why,
            digest::work_item_key::webhook_unverifiable(
                &conn.connection_id,
                &spec.external_event_id,
            ),
            Some(conn.connection_id.to_string()),
            json!({
                "connection_id": conn.connection_id.to_string(),
                "external_event_id": spec.external_event_id,
                "reject": why,
            }),
        )
        .await?;
        return Ok(WebhookOutcome {
            result: json!({
                "outcome": "parked_unverifiable",
                "connection_id": conn.connection_id.to_string(),
                "external_event_id": spec.external_event_id,
                "reject": why,
                "work_item_id": wi.to_string(),
            }),
            payment_id: None,
            work_item_id: Some(wi),
            event_row_id: None,
            denied_reason: None,
        });
    }

    // Now parse — verification precedes any trust in parsed content.
    let parsed: serde_json::Value = match serde_json::from_str::<serde_json::Value>(&spec.raw) {
        Ok(v) => v,
        Err(_) => {
            let wi = park(
                tx,
                ctx,
                "psp.webhook.unverifiable",
                "malformed_body",
                digest::work_item_key::webhook_unverifiable(
                    &conn.connection_id,
                    &spec.external_event_id,
                ),
                Some(conn.connection_id.to_string()),
                json!({"external_event_id": spec.external_event_id, "reject": "malformed_body"}),
            )
            .await?;
            return Ok(WebhookOutcome {
                result: json!({
                    "outcome": "parked_unverifiable",
                    "reject": "malformed_body",
                    "work_item_id": wi.to_string(),
                }),
                payment_id: None,
                work_item_id: Some(wi),
                event_row_id: None,
                denied_reason: None,
            });
        }
    };
    if parsed.to_string().len() > MAX_JSON_BYTES {
        return Err(ProviderError::forbidden("payload_size_bound"));
    }

    // (3) Provider-message dedupe — `(connector_id, external_event_id)`
    // claim through the substrate inbox. A re-delivery answers the
    // recorded receipt.
    let connector_id = format!("psp:{}:{}", conn.provider, conn.connection_key);
    let rec = inbox::record(
        tx,
        &NewInboxMessage {
            connector_id: connector_id.clone(),
            external_event_id: spec.external_event_id.clone(),
            payload: parsed.clone(),
            payload_ref: None,
            handler: Some(WEBHOOK_HANDLER.to_string()),
            entity_id: Some(entity),
            correlation_id: Some(format!("psp-webhook:{}", spec.external_event_id)),
            max_attempts: 3,
        },
    )
    .await
    .map_err(ProviderError::from)?;
    let message = match rec {
        RecordOutcome::Duplicate(existing) => {
            return Ok(WebhookOutcome {
                result: json!({
                    "outcome": "deduplicated",
                    "connection_id": conn.connection_id.to_string(),
                    "external_event_id": spec.external_event_id,
                    "receipt": existing.receipt,
                }),
                payment_id: None,
                work_item_id: None,
                event_row_id: None,
                denied_reason: None,
            });
        }
        RecordOutcome::Recorded(row) => row,
    };

    // Claim this exact message — a fenced single-row claim (the batch
    // claim path would pick unrelated work).
    let owner = format!("psp-webhook:{}", inv.command_id);
    let fencing = tx
        .query_one(rowutil::stmt(
            "UPDATE inbox_messages SET state = 'PROCESSING', lease_owner = $2, \
             fencing = fencing + 1, lease_expiry = NOW() + 30000 * INTERVAL '1ms', \
             updated_at = NOW() \
             WHERE message_id = $1::uuid AND state = 'RECEIVED' \
             RETURNING fencing::text AS fencing",
            vec![message.message_id.to_string().into(), owner.clone().into()],
        ))
        .await
        .map_err(ProviderError::storage)?
        .and_then(|r| rowutil::req_str(&r, "fencing").ok())
        .and_then(|s| s.parse::<i64>().ok())
        .ok_or_else(|| ProviderError::retryable("inbox_claim_contended"))?;
    let lease = Lease {
        owner,
        fencing,
        lease_ms: 30_000,
    };

    // (4) Normalize — the typed event. An unknown `type` parks: the
    // event recorded but nothing was applied.
    let (event_outcome, event_row_id, work_item_id, payment_id) =
        match normalize_and_apply(tx, ctx, inv, &conn, &parsed, spec).await? {
            Some(v) => v,
            None => {
                // recorded but unprocessable
                let wi = park(
                    tx,
                    ctx,
                    "psp.webhook.unprocessable",
                    "unknown_event_type",
                    digest::work_item_key::unknown_dispatch(
                        &conn.connection_id,
                        &spec.external_event_id,
                    ),
                    Some(conn.connection_id.to_string()),
                    json!({
                        "connection_id": conn.connection_id.to_string(),
                        "external_event_id": spec.external_event_id,
                    }),
                )
                .await?;
                (json!({
                    "outcome": "parked_unprocessable",
                    "work_item_id": wi.to_string(),
                }), None, Some(wi), None)
            }
        };

    // (5) The processing receipt — the replay answer.
    inbox::complete(
        tx,
        message.message_id,
        &lease,
        json!({
            "outcome": event_outcome["outcome"].clone(),
            "event_row_id": event_row_id.map(|e| e.to_string()),
        }),
    )
    .await
    .map_err(ProviderError::from)?;

    Ok(WebhookOutcome {
        result: event_outcome,
        payment_id,
        work_item_id,
        event_row_id,
        denied_reason: None,
    })
}

/// Parse + classify + apply one verified event. `Ok(None)` means the
/// envelope wasn't a known payment event (parked by the caller).
async fn normalize_and_apply(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    conn: &ConnectionRow,
    envelope: &serde_json::Value,
    spec: &WebhookSpec,
) -> Result<
    Option<(serde_json::Value, Option<Uuid>, Option<Uuid>, Option<Uuid>)>,
    ProviderError,
> {
    let kind_str = envelope["type"].as_str().unwrap_or_default();
    let kind = match ProviderEventKind::from_type(kind_str) {
        Some(k) => k,
        None => return Ok(None),
    };
    let data = &envelope["data"];
    let provider_ref = data["provider_ref"].as_str().map(|s| s.to_string());
    let amount = data["amount"]
        .as_str()
        .and_then(|s| s.parse::<rust_decimal::Decimal>().ok());
    let currency = data["currency"].as_str().map(|s| s.to_string());
    let occurred_at = DateTime::<Utc>::from_timestamp(spec.timestamp, 0)
        .unwrap_or_else(Utc::now);

    // Resolve the dispatch — provider_ref first (authoritative), then
    // the intent id the sandbox echoes back.
    let dispatch = match &provider_ref {
        Some(pref) => {
            rows::get_dispatch_by_provider_ref(tx, ctx.entity_id(), conn.connection_id, pref).await?
        }
        None => None,
    };
    let dispatch = match dispatch {
        Some(d) => Some(d),
        None => {
            match data["intent_id"].as_str().and_then(|s| s.parse::<Uuid>().ok()) {
                Some(iid) => {
                    rows::get_dispatch_by_intent(tx, ctx.entity_id(), iid).await?
                        .filter(|d| d.connection_id == conn.connection_id)
                }
                None => None,
            }
        }
    };

    // Material check — amount/currency must match the frozen dispatch
    // material before anything moves.
    let material_ok = match (&dispatch, amount, &currency) {
        (Some(d), amt, cur) => {
            let amount_ok = amt.map(|a| a == d.amount).unwrap_or(true);
            let currency_ok = cur
                .as_ref()
                .map(|c| c.eq_ignore_ascii_case(&d.currency))
                .unwrap_or(true);
            amount_ok && currency_ok
        }
        _ => true,
    };

    let (applied, parked_why, work_item_id) = match &dispatch {
        None => {
            let wi = park(
                tx,
                ctx,
                "psp.event.unknown_dispatch",
                "provider_ref_unknown",
                digest::work_item_key::unknown_dispatch(
                    &conn.connection_id,
                    &spec.external_event_id,
                ),
                Some(conn.connection_id.to_string()),
                json!({
                    "connection_id": conn.connection_id.to_string(),
                    "external_event_id": spec.external_event_id,
                    "provider_ref": provider_ref,
                    "kind": kind_str,
                }),
            )
            .await?;
            (EventApply::Parked, Some("unknown_dispatch"), Some(wi))
        }
        Some(d) if !material_ok => {
            let wi = park(
                tx,
                ctx,
                "psp.event.material_mismatch",
                "material_mismatch",
                digest::work_item_key::material_mismatch(
                    &d.dispatch_id,
                    &spec.external_event_id,
                ),
                Some(d.dispatch_id.to_string()),
                json!({
                    "dispatch_id": d.dispatch_id.to_string(),
                    "external_event_id": spec.external_event_id,
                    "kind": kind_str,
                    "amount": amount.map(|a| a.to_string()),
                    "currency": currency,
                }),
            )
            .await?;
            (EventApply::Conflict, Some("material_mismatch"), Some(wi))
        }
        Some(d) => {
            let target = kind.target_state();
            if d.state.allows(target) {
                (EventApply::Applied, None, None)
            } else {
                // Superseded = same-state/retrograde replay under a new
                // event id (harmless); Conflict = a contradiction (e.g.
                // settled-after-failed) an operator must see.
                let contradictory = matches!(
                    (d.state, target),
                    (DispatchState::Settled, DispatchState::Failed)
                        | (DispatchState::Failed, DispatchState::Settled)
                        | (DispatchState::Failed, DispatchState::Submitted)
                        | (DispatchState::Refunded | DispatchState::Chargeback, _)
                );
                if contradictory {
                    let wi = park(
                        tx,
                        ctx,
                        "psp.event.conflict",
                        "state_contradiction",
                        digest::work_item_key::material_mismatch(
                            &d.dispatch_id,
                            &spec.external_event_id,
                        ),
                        Some(d.dispatch_id.to_string()),
                        json!({
                            "dispatch_id": d.dispatch_id.to_string(),
                            "external_event_id": spec.external_event_id,
                            "kind": kind_str,
                            "state": d.state.as_str(),
                        }),
                    )
                    .await?;
                    (EventApply::Conflict, Some("state_contradiction"), Some(wi))
                } else {
                    (EventApply::Superseded, Some("superseded"), None)
                }
            }
        }
    };

    // Claim the provider event — `(entity, connection, provider_event_id)`
    // UNIQUE. A redelivery under the same event id dedupes here even if
    // it rode a different transport id.
    let ev = ProviderEventRow {
        provider_event_row_id: digest::provider_event_row_id(
            &ctx.entity_id(),
            &conn.connection_id,
            &spec.external_event_id,
        ),
        entity_id: ctx.entity_id(),
        connection_id: conn.connection_id,
        dispatch_id: dispatch.as_ref().map(|d| d.dispatch_id),
        provider_event_id: spec.external_event_id.clone(),
        kind,
        provider_ref: provider_ref.clone(),
        amount,
        currency: currency.clone(),
        event_source: "PROVIDER".to_string(),
        occurred_at,
        applied,
        payment_id: None,
        work_item_id,
        raw: parsed_event(envelope),
        received_command_id: inv.command_id,
        received_at: Utc::now(),
    };
    let inserted = match rows::insert_event(tx, &ev).await? {
        Some(r) => r,
        None => {
            // Exact event replay under a different command key —
            // answer, never re-apply.
            return Ok(Some((
                json!({
                    "outcome": "deduplicated",
                    "provider_event_id": spec.external_event_id,
                    "kind": kind_str,
                }),
                None,
                None,
                None,
            )));
        }
    };

    if inserted.applied != EventApply::Applied {
        return Ok(Some((
            json!({
                "outcome": match applied {
                    EventApply::Parked => "parked",
                    EventApply::Conflict => "conflict",
                    _ => "superseded",
                },
                "provider_event_id": spec.external_event_id,
                "kind": kind_str,
                "applied": applied.as_str(),
                "work_item_id": work_item_id.map(|w| w.to_string()),
                "reason": parked_why,
            }),
            Some(inserted.provider_event_row_id),
            work_item_id,
            None,
        )));
    }

    // Apply the typed transition — the money moves only here.
    let d = dispatch.unwrap();
    let (payment_id, final_outcome) = apply_transition(
        tx,
        ctx,
        inv,
        conn,
        &d,
        &inserted,
    )
    .await?;

    Ok(Some((
        json!({
            "outcome": final_outcome,
            "provider_event_id": spec.external_event_id,
            "kind": kind_str,
            "dispatch_id": d.dispatch_id.to_string(),
            "state": kind.target_state().as_str(),
            "payment_id": payment_id.map(|p| p.to_string()),
        }),
        Some(inserted.provider_event_row_id),
        work_item_id,
        payment_id,
    )))
}

/// The stored raw document — the event's `data` plus its declared id/type.
fn parsed_event(envelope: &serde_json::Value) -> serde_json::Value {
    json!({
        "id": envelope["id"],
        "type": envelope["type"],
        "occurred_at": envelope["occurred_at"],
        "data": envelope["data"],
    })
}

/// Apply a classified APPLIED event — fenced dispatch transition + the
/// substrate effect finalize + (for SETTLED) the money booking.
async fn apply_transition(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    conn: &ConnectionRow,
    d: &DispatchRow,
    ev: &ProviderEventRow,
) -> Result<(Option<Uuid>, &'static str), ProviderError> {
    let target = ev.kind.target_state();
    match ev.kind {
        ProviderEventKind::Settled => {
            // Effect finalize — CONFIRMED through the stored lease, or the
            // reconcile path when the effect parked OUTCOME_UNKNOWN.
            if d.reconciliation == Some(DispatchReconciliation::Parked) {
                effects::reconcile(
                    tx,
                    d.effect_id,
                    ReconcileAction::Confirmed,
                    &format!("psp-event:{}", ev.provider_event_id),
                )
                .await
                .map_err(ProviderError::from)?;
            } else {
                let lease = d
                    .lease()
                    .ok_or_else(|| ProviderError::dependency("dispatch_lease_missing"))?;
                effects::confirm(
                    tx,
                    d.effect_id,
                    &lease,
                    Some(&ev.provider_event_id),
                    Some(json!({
                        "provider_event_id": ev.provider_event_id,
                        "occurred_at": ev.occurred_at.to_rfc3339(),
                    })),
                )
                .await
                .map_err(ProviderError::from)?;
            }
            // Book the payment — provider_source claim is the dedupe
            // backstop; `intent:{id}` source_ref is the money authority's
            // own uniqueness.
            let mut spec = super::dispatch::record_spec(d)?;
            spec.provider_source = Some(super::dispatch::provider_source(
                &conn.provider,
                &conn.connection_key,
                &ev.provider_event_id,
            ));
            let outcome = st_payments::record(
                tx,
                ctx,
                inv,
                st::PaymentKind::Payment,
                &spec,
            )
            .await
            .map_err(ProviderError::from)?;
            let payment_id = outcome.payment_id;
            // Link the payment onto the intent + dispatch in the same tx.
            link_payment(tx, ctx, d, payment_id).await?;
            let d2 = rows::transition_dispatch(
                tx,
                d,
                DispatchState::Settled,
                Some(payment_id),
                1,
            )
            .await?;
            if d.reconciliation == Some(DispatchReconciliation::Parked) {
                // The real webhook resolved the park itself.
                rows::set_reconciliation(tx, &d2, DispatchReconciliation::Reconciled).await?;
            }
            Ok((Some(payment_id), "applied"))
        }
        ProviderEventKind::Failed => {
            if d.reconciliation == Some(DispatchReconciliation::Parked) {
                effects::reconcile(
                    tx,
                    d.effect_id,
                    ReconcileAction::Failed,
                    &format!("psp-event:{}", ev.provider_event_id),
                )
                .await
                .map_err(ProviderError::from)?;
            } else {
                let lease = d
                    .lease()
                    .ok_or_else(|| ProviderError::dependency("dispatch_lease_missing"))?;
                effects::fail(
                    tx,
                    d.effect_id,
                    &lease,
                    &Failure {
                        class: FailureClass::Permanent,
                        code: ev
                            .raw
                            .pointer("/data/code")
                            .and_then(|v| v.as_str())
                            .unwrap_or("provider_failed")
                            .to_string(),
                        reason: ev
                            .raw
                            .pointer("/data/reason")
                            .and_then(|v| v.as_str())
                            .unwrap_or("provider_declined")
                            .to_string(),
                    },
                )
                .await
                .map_err(ProviderError::from)?;
            }
            let d2 = rows::transition_dispatch(tx, d, DispatchState::Failed, None, 1).await?;
            if d.reconciliation == Some(DispatchReconciliation::Parked) {
                rows::set_reconciliation(tx, &d2, DispatchReconciliation::Reconciled).await?;
            }
            let wi = super::dispatch::park_dispatch_work_item(
                tx,
                ctx,
                "psp.dispatch.failed",
                "provider_failed",
                digest::work_item_key::dispatch_failed(&d.dispatch_id),
                &d2,
                json!({"provider_event_id": ev.provider_event_id}),
            )
            .await?;
            let _ = wi;
            Ok((None, "applied"))
        }
        ProviderEventKind::Refunded | ProviderEventKind::Chargeback => {
            let d2 = rows::transition_dispatch(tx, d, target, None, 1).await?;
            let item = if ev.kind == ProviderEventKind::Refunded {
                "psp.dispatch.refunded"
            } else {
                "psp.dispatch.chargeback"
            };
            let dedupe = if ev.kind == ProviderEventKind::Refunded {
                digest::work_item_key::dispatch_refunded(&d.dispatch_id)
            } else {
                digest::work_item_key::dispatch_chargeback(&d.dispatch_id)
            };
            super::dispatch::park_dispatch_work_item(
                tx,
                ctx,
                item,
                "post_settlement_edge",
                dedupe,
                &d2,
                json!({"provider_event_id": ev.provider_event_id}),
            )
            .await?;
            Ok((None, "applied"))
        }
        _ => {
            // Accepted/Submitted — the transition itself, no finalize.
            rows::transition_dispatch(tx, d, target, None, 1).await?;
            Ok((None, "applied"))
        }
    }
}

/// Stamp `payment_records.intent_id` + move the intent lifecycle — the
/// same tx as the booking (mirrors C05's sandbox release).
async fn link_payment(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    d: &DispatchRow,
    payment_id: Uuid,
) -> Result<(), ProviderError> {
    let _ = ctx;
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
