//! The command surface of `finance::integrations::document_delivery` —
//! every write is a command through `uow::execute` (receipt + effects +
//! audit in the same tx). Dispatch carries NO posting scope: a delivery
//! never produces ledger effects (§7.5 — rendering must not mutate
//! financial state).

use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::{DocumentKind, DocumentSide};

use crate::finance::documents_out::outbound::Content;

use super::error::DeliveryError;
use super::intents;
use super::rows;
use super::types::*;

/// Command-type vocabulary (the `command_type` on receipts).
pub const OP_DISPATCH: &str = "document_delivery.dispatch";
pub const OP_REQUEUE: &str = "document_delivery.requeue";

const EFFECT_DELIVERY: &str = "DELIVERY_INTENT";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), DeliveryError> {
    if !ctx.has_capability(cap) {
        return Err(DeliveryError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

/// The delivery capability follows the document's posting side —
/// receivable-side kinds gate on `invoice:issue`, payable-side on
/// `bill:post` (the lane has no dedicated delivery vocabulary in v1;
/// documented in contract-impact).
fn delivery_capability(kind: DocumentKind) -> &'static str {
    match kind.side() {
        DocumentSide::Receivable => capability::INVOICE_ISSUE,
        DocumentSide::Payable => capability::BILL_POST,
    }
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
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
        posting: None,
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

/// `document_delivery.dispatch` — resolve recipient, render + store the
/// content-addressed artifact, pin the intent, enqueue the leased job.
/// All inside the command tx: either the whole delivery setup lands or
/// nothing does.
pub async fn dispatch(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DispatchSpec,
) -> Result<Execution, DeliveryError> {
    // Cheap outer gate covers both side vocabularies; the handler re-pins
    // to the stored kind like C02's issue path.
    if !ctx.has_capability(capability::INVOICE_ISSUE) && !ctx.has_capability(capability::BILL_POST)
    {
        return Err(DeliveryError::forbidden("capability:document:issue"));
    }
    let echo = serde_json::json!({
        "header_id": spec.header_id.to_string(),
        "channel": spec.channel.as_str(),
        "recipient_channel_id": spec.recipient_channel_id.map(|u| u.to_string()),
        "locale": spec.locale,
        "purpose": spec.purpose,
    });
    let env = envelope(
        ctx,
        OP_DISPATCH,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "commercial_document".into(),
            resource_id: spec.header_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let header =
                doc_rows::get_header_for_update(tx, &inv.context.entity_id(), &spec.header_id)
                    .await
                    .map_err(DeliveryError::from)
                    .map_err(DeliveryError::into_command)?
                    .ok_or_else(|| DeliveryError::not_found("document", spec.header_id))
                    .map_err(DeliveryError::into_command)?;
            require(&inv.context, delivery_capability(header.kind))
                .map_err(DeliveryError::into_command)?;
            let outcome = intents::dispatch(tx, &inv.context, &inv, &spec, &Content::Document)
                .await
                .map_err(DeliveryError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "intent_id": outcome.intent_id.to_string(),
                    "dedupe_key": outcome.dedupe_key,
                    "deduplicated": outcome.deduplicated,
                    "recipient_channel_id": outcome.recipient_channel_id.map(|u| u.to_string()),
                    "recipient_address": outcome.recipient_address,
                    "artifact_id": outcome.artifact_id.to_string(),
                    "content_hash": outcome.content_hash,
                    "job_id": outcome.job_id.to_string(),
                    "provider_message_key": outcome.provider_message_key,
                }),
                vec![
                    bid("DELIVERY_INTENT", outcome.intent_id),
                    bid("COMMERCIAL_DOCUMENT", spec.header_id),
                ],
                vec![effect(
                    EFFECT_DELIVERY,
                    "delivery:0".into(),
                    header.book_id,
                    Some(outcome.intent_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(DeliveryError::from)
}

/// `document_delivery.requeue` — a fresh leased job for a DEAD intent.
/// Same document number, snapshot, provider key — a new enqueue
/// generation.
pub async fn requeue(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RequeueSpec,
) -> Result<Execution, DeliveryError> {
    if !ctx.has_capability(capability::INVOICE_ISSUE) && !ctx.has_capability(capability::BILL_POST)
    {
        return Err(DeliveryError::forbidden("capability:document:issue"));
    }
    let echo = serde_json::json!({
        "intent_id": spec.intent_id.to_string(),
    });
    let env = envelope(
        ctx,
        OP_REQUEUE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "delivery_intent".into(),
            resource_id: spec.intent_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            // Capability re-pins to the stored document's side.
            let intent = rows::get_intent(tx, &inv.context.entity_id(), &spec.intent_id)
                .await
                .map_err(DeliveryError::into_command)?
                .ok_or_else(|| DeliveryError::not_found("delivery_intent", spec.intent_id))
                .map_err(DeliveryError::into_command)?;
            let kind = DocumentKind::parse(&intent.document_kind)
                .ok_or_else(|| DeliveryError::dependency("document_kind_decode"))
                .map_err(DeliveryError::into_command)?;
            require(&inv.context, delivery_capability(kind))
                .map_err(DeliveryError::into_command)?;
            let outcome = intents::requeue(tx, &inv.context, &inv, &spec)
                .await
                .map_err(DeliveryError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "intent_id": outcome.intent_id.to_string(),
                    "enqueue_seq": outcome.enqueue_seq,
                    "job_id": outcome.job_id.to_string(),
                }),
                vec![bid("DELIVERY_INTENT", outcome.intent_id)],
                vec![effect(
                    EFFECT_DELIVERY,
                    "delivery:0".into(),
                    None,
                    Some(outcome.intent_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(DeliveryError::from)
}
