//! The command surface of `finance::integrations::payments` — every
//! write is a typed command through `uow::execute` (receipt + effects +
//! audit in the same tx). Capability mapping (the fixed §8.1 vocabulary):
//!
//! - `psp.connection.open` / `psp.connection.request_activation` /
//!   `psp.connection.activate` → `payment:release` (the activation grant
//!   approver carries `payment:approve`)
//! - `psp.dispatch.submit` → `payment:release`
//! - `psp.webhook.receive` / `psp.dispatch.reconcile` /
//!   `psp.dispatch.attest` → `payment:reconcile`
//! - `psp.settlement.pull` / `psp.settlement.land` → `bank:import`
//!
//! Commands that park evidence/WorkItems but deny the business action
//! (activation-gate dispatch, material mismatch, parked re-dispatch)
//! return a recorded DENIED receipt — the park commits with the denial.

use std::sync::Arc;

use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::connector::PaymentConnector;
use super::error::ProviderError;
use super::types::*;
use super::{connections, digest, dispatch, recover, settlement, webhooks};

const EFFECT_CONNECTION: &str = "PSP_CONNECTION";
const EFFECT_DISPATCH: &str = "PSP_DISPATCH";
const EFFECT_EVENT: &str = "PSP_PROVIDER_EVENT";
const EFFECT_REPORT: &str = "PSP_SETTLEMENT_REPORT";
const EFFECT_EXTERNAL: &str = "EXTERNAL_EFFECT";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
const EFFECT_PAYMENT: &str = "PAYMENT_RECORD";
const EFFECT_IMPORT: &str = "BANK_IMPORT";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ProviderError> {
    if !ctx.has_capability(cap) {
        return Err(ProviderError::forbidden(format!("capability:{cap}")));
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

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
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

// ---------------------------------------------------------------------------
// psp.connection.open / request_activation / activate
// ---------------------------------------------------------------------------

/// `psp.connection.open` — register the server-owned provider
/// connection. The connection records the provider identity it expects;
/// at dispatch the connector's `descriptor.provider_id` must equal it
/// (a real PSP adapter slotting in later declares the same provider id).
pub async fn open_connection(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: OpenConnectionSpec,
) -> Result<Execution, ProviderError> {
    require(ctx, capability::PAYMENT_RELEASE)?;
    let payload = serde_json::json!({
        "provider": spec.provider,
        "connection_key": spec.connection_key,
        "mode": spec.mode.as_str(),
        "bank_account_id": spec.bank_account_id.to_string(),
    });
    let env = envelope(
        ctx,
        command::CONNECTION_OPEN,
        idempotency_key,
        payload,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (conn, deduped) = connections::open(tx, &inv.context, &inv, &spec.provider, &spec)
                .await
                .map_err(ProviderError::into_command)?;
            let result = serde_json::json!({
                "connection_id": conn.connection_id.to_string(),
                "provider": conn.provider,
                "connection_key": conn.connection_key,
                "mode": conn.mode.as_str(),
                "status": conn.status.as_str(),
                "deduplicated": deduped,
            });
            Ok(uow::succeeded(
                result,
                vec![bid(EFFECT_CONNECTION, conn.connection_id)],
                vec![effect(
                    EFFECT_CONNECTION,
                    "connection:0".into(),
                    conn.bank_account_id.into(),
                    Some(conn.connection_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProviderError::from)
}

/// `psp.connection.request_activation` — open the bound live-activation
/// approval.
pub async fn request_activation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RequestActivationSpec,
) -> Result<Execution, ProviderError> {
    require(ctx, capability::PAYMENT_RELEASE)?;
    let payload = serde_json::json!({ "connection_id": spec.connection_id.to_string() });
    let env = envelope(
        ctx,
        command::CONNECTION_REQUEST_ACTIVATION,
        idempotency_key,
        payload,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = connections::request_activation(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProviderError::into_command)?;
            let approval_id: Uuid = result["approval_id"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or_default();
            let mut bids = vec![
                bid(EFFECT_CONNECTION, spec.connection_id),
                bid("APPROVAL", approval_id),
            ];
            if let Some(w) = result["work_item_id"].as_str() {
                bids.push(bid(EFFECT_WORK_ITEM, w));
            }
            Ok(uow::succeeded(
                result,
                bids,
                vec![
                    effect(
                        EFFECT_CONNECTION,
                        "connection:0".into(),
                        None,
                        Some(spec.connection_id.to_string()),
                    ),
                    effect(
                        "APPROVAL",
                        "approval:0".into(),
                        None,
                        Some(approval_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(ProviderError::from)
}

/// `psp.connection.activate` — the approver's bound decision + consume.
pub async fn activate_connection(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ActivateSpec,
) -> Result<Execution, ProviderError> {
    require(ctx, capability::PAYMENT_RELEASE)?;
    let payload = serde_json::json!({
        "connection_id": spec.connection_id.to_string(),
        "approval_id": spec.approval_id.to_string(),
        "decision": spec.decision,
    });
    let env = envelope(
        ctx,
        command::CONNECTION_ACTIVATE,
        idempotency_key,
        payload,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = connections::activate(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProviderError::into_command)?;
            if let Some(reason) = outcome.denied_reason {
                return Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "FORBIDDEN",
                    &reason,
                    outcome.result,
                ));
            }
            Ok(uow::succeeded(
                outcome.result,
                vec![bid(EFFECT_CONNECTION, outcome.connection_id)],
                vec![effect(
                    EFFECT_CONNECTION,
                    "connection:0".into(),
                    None,
                    Some(outcome.connection_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProviderError::from)
}

// ---------------------------------------------------------------------------
// psp.dispatch.submit
// ---------------------------------------------------------------------------

/// `psp.dispatch.submit` — dispatch an APPROVED payment intent through
/// the connection's connector. Denied paths (activation gate, parked
/// re-dispatch) record a DENIED receipt with the parked WorkItem.
pub async fn submit_dispatch(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DispatchSpec,
    connector: Arc<dyn PaymentConnector>,
) -> Result<Execution, ProviderError> {
    require(ctx, capability::PAYMENT_RELEASE)?;
    let payload = serde_json::json!({
        "intent_id": spec.intent_id.to_string(),
        "connection_key": spec.connection_key,
    });
    let env = envelope(
        ctx,
        command::DISPATCH_SUBMIT,
        idempotency_key,
        payload,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = dispatch::submit(tx, &inv.context, &inv, &spec, &connector)
                .await
                .map_err(ProviderError::into_command)?;
            if let Some(reason) = &outcome.denied_reason {
                return Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "FORBIDDEN",
                    reason,
                    outcome.result,
                ));
            }
            let mut bids = vec![bid("PAYMENT_INTENT", spec.intent_id)];
            let mut effects = vec![];
            if let Some(d) = outcome.dispatch_id {
                bids.push(bid(EFFECT_DISPATCH, d));
                effects.push(effect(
                    EFFECT_DISPATCH,
                    "dispatch:0".into(),
                    None,
                    Some(d.to_string()),
                ));
            }
            if let Some(e) = outcome.effect_id {
                bids.push(bid(EFFECT_EXTERNAL, e));
                effects.push(effect(
                    EFFECT_EXTERNAL,
                    "effect:0".into(),
                    None,
                    Some(e.to_string()),
                ));
            }
            if let Some(w) = outcome.work_item_id {
                bids.push(bid(EFFECT_WORK_ITEM, w));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    None,
                    Some(w.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(ProviderError::from)
}

// ---------------------------------------------------------------------------
// psp.webhook.receive
// ---------------------------------------------------------------------------

/// `psp.webhook.receive` — verify + dedupe + normalize + apply a
/// provider webhook. No posting scope on the envelope: a settle event
/// books at the dispatch's frozen `value_date` (the inner
/// `payments::record` period-checks that date itself).
pub async fn receive_webhook(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: WebhookSpec,
) -> Result<Execution, ProviderError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let payload = serde_json::json!({
        "provider": spec.provider,
        "connection_key": spec.connection_key,
        "external_event_id": spec.external_event_id,
        "timestamp": spec.timestamp,
        "signature": spec.signature,
        // The raw body is digest-bound; its contents land on the event row.
        "raw_sha256": digest::sha256_bytes_hex(spec.raw.as_bytes()),
    });
    let env = envelope(
        ctx,
        command::WEBHOOK_RECEIVE,
        idempotency_key,
        payload,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = webhooks::receive(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProviderError::into_command)?;
            if let Some(reason) = &outcome.denied_reason {
                return Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "FORBIDDEN",
                    reason,
                    outcome.result,
                ));
            }
            let mut bids = vec![];
            let mut effects = vec![];
            if let Some(e) = outcome.event_row_id {
                bids.push(bid(EFFECT_EVENT, e));
                effects.push(effect(
                    EFFECT_EVENT,
                    "event:0".into(),
                    None,
                    Some(e.to_string()),
                ));
            }
            if let Some(p) = outcome.payment_id {
                bids.push(bid(EFFECT_PAYMENT, p));
                effects.push(effect(
                    EFFECT_PAYMENT,
                    "payment:0".into(),
                    ctx_book_placeholder(&spec, p),
                    Some(p.to_string()),
                ));
            }
            if let Some(w) = outcome.work_item_id {
                bids.push(bid(EFFECT_WORK_ITEM, w));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    None,
                    Some(w.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(ProviderError::from)
}

fn ctx_book_placeholder(_spec: &WebhookSpec, _payment: Uuid) -> Option<Uuid> {
    None
}

// ---------------------------------------------------------------------------
// psp.dispatch.reconcile / attest
// ---------------------------------------------------------------------------

/// `psp.dispatch.reconcile` — resolve a parked dispatch by querying the
/// provider. Denied when the dispatch isn't parked.
pub async fn reconcile_dispatch(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ReconcileSpec,
    connector: Arc<dyn PaymentConnector>,
) -> Result<Execution, ProviderError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let payload = serde_json::json!({ "dispatch_id": spec.dispatch_id.to_string() });
    let env = envelope(
        ctx,
        command::DISPATCH_RECONCILE,
        idempotency_key,
        payload,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = recover::reconcile(tx, &inv.context, &inv, &spec, &connector)
                .await
                .map_err(ProviderError::into_command)?;
            if let Some(reason) = &outcome.denied_reason {
                return Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "FORBIDDEN",
                    reason,
                    outcome.result,
                ));
            }
            let mut bids = vec![bid(EFFECT_DISPATCH, spec.dispatch_id)];
            let mut effects = vec![effect(
                EFFECT_DISPATCH,
                "dispatch:0".into(),
                None,
                Some(spec.dispatch_id.to_string()),
            )];
            if let Some(p) = outcome.payment_id {
                bids.push(bid(EFFECT_PAYMENT, p));
                effects.push(effect(
                    EFFECT_PAYMENT,
                    "payment:0".into(),
                    None,
                    Some(p.to_string()),
                ));
            }
            if let Some(w) = outcome.work_item_id {
                bids.push(bid(EFFECT_WORK_ITEM, w));
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    "work-item:0".into(),
                    None,
                    Some(w.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(ProviderError::from)
}

/// `psp.dispatch.attest` — operator-attested resolution of a parked
/// dispatch; the attestation lands as an `OPERATOR`-origin provider
/// event.
pub async fn attest_dispatch(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AttestSpec,
) -> Result<Execution, ProviderError> {
    require(ctx, capability::PAYMENT_RECONCILE)?;
    let payload = serde_json::json!({
        "dispatch_id": spec.dispatch_id.to_string(),
        "attestation_ref": spec.attestation_ref,
    });
    let env = envelope(
        ctx,
        command::DISPATCH_ATTEST,
        idempotency_key,
        payload,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = recover::attest(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProviderError::into_command)?;
            if let Some(reason) = &outcome.denied_reason {
                return Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "FORBIDDEN",
                    reason,
                    outcome.result,
                ));
            }
            let mut bids = vec![bid(EFFECT_DISPATCH, spec.dispatch_id)];
            let effects = vec![effect(
                EFFECT_DISPATCH,
                "dispatch:0".into(),
                None,
                Some(spec.dispatch_id.to_string()),
            )];
            if let Some(p) = outcome.payment_id {
                bids.push(bid(EFFECT_PAYMENT, p));
            }
            if let Some(w) = outcome.work_item_id {
                bids.push(bid(EFFECT_WORK_ITEM, w));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(ProviderError::from)
}

// ---------------------------------------------------------------------------
// psp.settlement.pull / land
// ---------------------------------------------------------------------------

/// `psp.settlement.pull` — fetch the provider's settlement report for a
/// window and stage the normalized lines.
pub async fn pull_settlement(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SettlementPullSpec,
    connector: Arc<dyn PaymentConnector>,
) -> Result<Execution, ProviderError> {
    require(ctx, capability::BANK_IMPORT)?;
    let payload = serde_json::json!({
        "connection_id": spec.connection_id.to_string(),
        "window_from": spec.window_from.to_db_string(),
        "window_to": spec.window_to.to_db_string(),
    });
    let env = envelope(
        ctx,
        command::SETTLEMENT_PULL,
        idempotency_key,
        payload,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = settlement::pull(tx, &inv.context, &inv, &spec, &connector)
                .await
                .map_err(ProviderError::into_command)?;
            if let Some(reason) = &outcome.denied_reason {
                return Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "FORBIDDEN",
                    reason,
                    outcome.result,
                ));
            }
            let mut bids = vec![];
            let mut effects = vec![];
            if let Some(r) = outcome.report_row_id {
                bids.push(bid(EFFECT_REPORT, r));
                effects.push(effect(
                    EFFECT_REPORT,
                    "report:0".into(),
                    None,
                    Some(r.to_string()),
                ));
            }
            if let Some(w) = outcome.work_item_id {
                bids.push(bid(EFFECT_WORK_ITEM, w));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(ProviderError::from)
}

/// `psp.settlement.land` — render the staged report to the canonical CSV
/// and run K01 stage → parse → commit; bank-line links write back.
pub async fn land_settlement(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SettlementLandSpec,
) -> Result<Execution, ProviderError> {
    require(ctx, capability::BANK_IMPORT)?;
    let payload = serde_json::json!({ "report_row_id": spec.report_row_id.to_string() });
    let env = envelope(
        ctx,
        command::SETTLEMENT_LAND,
        idempotency_key,
        payload,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = settlement::land(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProviderError::into_command)?;
            if let Some(reason) = &outcome.denied_reason {
                return Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "FORBIDDEN",
                    reason,
                    outcome.result,
                ));
            }
            let mut bids = vec![];
            let mut effects = vec![];
            if let Some(r) = outcome.report_row_id {
                bids.push(bid(EFFECT_REPORT, r));
            }
            if let Some(i) = outcome.import_id {
                bids.push(bid(EFFECT_IMPORT, i));
                effects.push(effect(
                    EFFECT_IMPORT,
                    "import:0".into(),
                    None,
                    Some(i.to_string()),
                ));
            }
            Ok(uow::succeeded(outcome.result, bids, effects))
        })
    })
    .await
    .map_err(ProviderError::from)
}
