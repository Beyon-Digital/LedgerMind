//! Dispatch + requeue — the write paths inside the command UoW.
//!
//! `dispatch` pins everything the delivery will ever need in ONE
//! transaction: header locked and ISSUED-verified, snapshot digest
//! recomputed against the frozen payload, recipient resolved and
//! write-once, artifact rendered + content-addressed + evidence
//! recorded, intent inserted under its dedupe key, delivery job
//! enqueued. A replay of the same command (idempotency key) never
//! reaches here — the UoW answers the stored receipt — but every step
//! is independently idempotent anyway, so a caller re-dispatching under
//! a NEW key with identical delivery params dedupes at each row
//! boundary instead of double-writing.
//!
//! `requeue` revives a DEAD intent: bumps the enqueue generation and
//! stages a fresh leased job — same document number, snapshot, and
//! provider key.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::digest as doc_digest;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::{DocumentHeader, DocumentStatus};
use crate::finance::documents_out::outbound::{self, Content};
use crate::finance::documents_out::preferences::{self, Scope};
use crate::finance::evidence::objects as evidence_objects;
use crate::finance::evidence::types::{
    EncryptionStatus, OriginChannel, RecordDocumentInput, RetentionClass,
};
use crate::finance::jobs::queue::NewJob;
use crate::finance::jobs::{outbox, queue};

use super::digest;
use super::error::DeliveryError;
use super::recipients;
use super::render;
use super::rows;
use super::types::*;

/// What `dispatch` produced — surfaced on the command receipt.
pub struct DispatchOutcome {
    pub intent_id: Uuid,
    pub dedupe_key: String,
    /// `true` when the (entity, dedupe_key) intent already existed — the
    /// caller's new idempotency key produced no second intent.
    pub deduplicated: bool,
    pub recipient_channel_id: Option<Uuid>,
    pub recipient_address: String,
    pub artifact_id: Uuid,
    pub content_hash: String,
    pub job_id: Uuid,
    pub provider_message_key: String,
}

/// What `requeue` produced.
pub struct RequeueOutcome {
    pub intent_id: Uuid,
    pub enqueue_seq: i32,
    pub job_id: Uuid,
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Render the snapshot and persist the content-addressed artifact +
/// its evidence record — shared by dispatch and the worker's self-heal
/// path. Idempotent by construction: the content hash IS the identity,
/// so a re-render resolves to the stored row and writes nothing.
pub async fn ensure_artifact(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    header: &DocumentHeader,
    snapshot: &serde_json::Value,
    snapshot_digest: &str,
    locale: &str,
    command_id: &Uuid,
) -> Result<RenderArtifact, DeliveryError> {
    let rendered = render::render_document(snapshot, locale)?;
    let entity_id = header.entity_id;
    if let Some(existing) = rows::get_artifact_by_identity(
        tx,
        &entity_id,
        &rendered.render_template,
        rendered.template_version,
        &rendered.locale,
        &rendered.content_hash,
    )
    .await?
    {
        return Ok(existing);
    }
    let document_number = header
        .document_number
        .clone()
        .unwrap_or_else(|| header.temporary_ref.clone());
    let artifact_id = digest::artifact_identity(
        &entity_id,
        &rendered.render_template,
        rendered.template_version,
        &rendered.locale,
        &rendered.content_hash,
    );
    let recorded = evidence_objects::record(
        tx,
        ctx,
        &RecordDocumentInput {
            document_type: ARTIFACT_DOCUMENT_TYPE.to_string(),
            origin_channel: OriginChannel::Async,
            received_at: None,
            retention_class: RetentionClass::Accounting,
            book_id: header.book_id,
            source_media_object_id: None,
            source_bucket: ARTIFACT_BUCKET.to_string(),
            source_object_key: digest::artifact_object_key(&artifact_id),
            checksum_sha256: rendered.content_hash.clone(),
            encryption_status: EncryptionStatus::Unencrypted,
            detail: serde_json::json!({
                "header_id": header.header_id.to_string(),
                "document_kind": header.kind.as_str(),
                "document_number": document_number,
                "render_template": rendered.render_template,
                "template_version": rendered.template_version,
                "locale": rendered.locale,
                "snapshot_digest": snapshot_digest,
            }),
            size_bytes: Some(rendered.body.len() as i64),
            version_media_object_id: None,
        },
    )
    .await
    .map_err(DeliveryError::from)?;
    let artifact = RenderArtifact {
        artifact_id,
        entity_id,
        header_id: header.header_id,
        document_kind: header.kind.as_str().to_string(),
        document_number,
        snapshot_digest: snapshot_digest.to_string(),
        render_template: rendered.render_template,
        template_version: rendered.template_version,
        locale: rendered.locale,
        mime_type: rendered.mime_type,
        content_hash: rendered.content_hash,
        body: rendered.body,
        evidence_id: recorded.object.evidence_id,
        created_command_id: Some(*command_id),
        created_at: None,
    };
    if !rows::insert_artifact(tx, &artifact).await? {
        // Concurrent insert won the content-addressed identity — the
        // stored row is byte-identical; read it back rather than fail.
        return rows::get_artifact_by_identity(
            tx,
            &entity_id,
            &artifact.render_template,
            artifact.template_version,
            &artifact.locale,
            &artifact.content_hash,
        )
        .await?
        .ok_or_else(|| DeliveryError::dependency("artifact_vanished"));
    }
    Ok(artifact)
}

/// Read the frozen snapshot for an issued header and verify its stored
/// digest recomputes — the render source is `commercial_document_snapshots`
/// only (never mutable draft state), and a digest mismatch is a
/// DEPENDENCY-level integrity failure, not a silent render of wrong bytes.
pub async fn load_verified_snapshot(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<(String, serde_json::Value), DeliveryError> {
    let (stored_digest, payload) = rows::get_snapshot(tx, entity_id, header_id)
        .await?
        .ok_or_else(|| DeliveryError::dependency("snapshot_missing"))?;
    let value: serde_json::Value =
        serde_json::from_str(&payload).map_err(|_| DeliveryError::dependency("snapshot_parse"))?;
    if doc_digest::snapshot_digest(&value) != stored_digest {
        return Err(DeliveryError::dependency("snapshot_digest_mismatch"));
    }
    Ok((stored_digest, value))
}

/// Dispatch one delivery intent for an issued document (handler body —
/// runs inside `uow::execute`), with the email it carries pinned beside it.
pub async fn dispatch(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &DispatchSpec,
    content: &Content,
) -> Result<DispatchOutcome, DeliveryError> {
    let entity_id = inv.context.entity_id();
    // `None` only on a schema without customer messages (module-DDL fixtures).
    let signer = match outbound::pins(tx).await? {
        true => Some(outbound::ready()?),
        false => None,
    };
    let header = doc_rows::get_header_for_update(tx, &entity_id, &spec.header_id)
        .await?
        .ok_or_else(|| DeliveryError::not_found("document", spec.header_id))?;
    if header.status != DocumentStatus::Issued {
        return Err(DeliveryError::forbidden("document_not_issued"));
    }
    let party_id = header
        .party_id
        .ok_or_else(|| DeliveryError::forbidden("recipient_missing"))?;

    let locale = spec
        .locale
        .clone()
        .unwrap_or_else(|| DEFAULT_LOCALE.to_string());
    rows::valid_locale(&locale)?;
    let purpose = spec
        .purpose
        .clone()
        .unwrap_or_else(|| DEFAULT_PURPOSE.to_string());
    rows::valid_purpose(&purpose)?;

    if preferences::blocked(tx, &party_id, content.scope()).await? {
        return Err(DeliveryError::forbidden("recipient_opted_out"));
    }

    // Recipient resolves NOW and pins — retries never re-resolve.
    let recipient = recipients::resolve(
        tx,
        &entity_id,
        &party_id,
        spec.channel,
        spec.recipient_channel_id.as_ref(),
    )
    .await?;

    let (snapshot_digest, snapshot) =
        load_verified_snapshot(tx, &entity_id, &spec.header_id).await?;
    let artifact = ensure_artifact(
        tx,
        ctx,
        &header,
        &snapshot,
        &snapshot_digest,
        &locale,
        &inv.command_id,
    )
    .await?;

    let dedupe_key = digest::intent_dedupe_key(
        &spec.header_id,
        &snapshot_digest,
        spec.channel.as_str(),
        &purpose,
        &locale,
    );
    let document_number = header
        .document_number
        .clone()
        .ok_or_else(|| DeliveryError::dependency("document_number_missing"))?;
    let intent = DeliveryIntent {
        intent_id: digest::intent_identity(&entity_id, &dedupe_key),
        entity_id,
        header_id: spec.header_id,
        document_kind: header.kind.as_str().to_string(),
        document_number,
        snapshot_digest: snapshot_digest.clone(),
        channel: spec.channel,
        party_id,
        recipient_channel_id: Some(recipient.contact_channel_id),
        recipient_address: Some(recipient.address.clone()),
        artifact_id: Some(artifact.artifact_id),
        status: IntentState::Queued,
        dedupe_key: dedupe_key.clone(),
        provider_message_key: String::new(), // set below — id depends on intent_id
        enqueue_seq: 1,
        attempt_count: 0,
        last_error_code: None,
        last_error_reason: None,
        delivered_at: None,
        delivery_receipt: None,
        dead_letter_id: None,
        created_command_id: inv.command_id,
        created_by_kind: ctx.principal().kind_str().to_string(),
        created_by_id: ctx.principal().id().to_string(),
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    let mut intent = intent;
    intent.provider_message_key = digest::provider_message_key(&intent.intent_id);

    let inserted = rows::insert_intent(tx, &intent).await?;
    let (deduplicated, stored) = if inserted {
        if let Some(signer) = &signer {
            outbound::pin(tx, inv, signer, &intent.intent_id, &spec.header_id, content).await?;
        }
        (false, intent.clone())
    } else {
        let stored = rows::get_intent_by_dedupe(tx, &entity_id, &dedupe_key)
            .await?
            .ok_or_else(|| DeliveryError::dependency("intent_vanished"))?;
        // Parameter drift under a replayed key is a typed conflict —
        // only an explicit channel pin can differ (kind, purpose,
        // locale are inside the key itself).
        if let Some(explicit) = spec.recipient_channel_id {
            if stored.recipient_channel_id != Some(explicit) {
                return Err(DeliveryError::idempotency_conflict(
                    "delivery_intent",
                    &dedupe_key,
                ));
            }
        }
        (true, stored)
    };

    // The delivery job — same dedupe key on deduped dispatch means this
    // enqueue also dedupes (or self-heals a lost job).
    let enqueued = queue::enqueue(
        tx,
        &ctx.tenant_id(),
        &NewJob {
            handler: DELIVER_HANDLER.to_string(),
            handler_version: DELIVER_HANDLER_VERSION,
            dedupe_key: digest::job_dedupe_key(&stored.intent_id, stored.enqueue_seq),
            input: serde_json::json!({
                "intent_id": stored.intent_id.to_string(),
                "entity_id": entity_id.to_string(),
            }),
            entity_id,
            book_id: header.book_id,
            command_id: Some(inv.command_id),
            effect_id: None,
            due_at: None,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            correlation_id: inv.context.correlation_id().map(str::to_string),
            causation_id: inv.context.causation_id().map(str::to_string),
        },
    )
    .await
    .map_err(DeliveryError::from)?;

    Ok(DispatchOutcome {
        intent_id: stored.intent_id,
        dedupe_key,
        deduplicated,
        recipient_channel_id: stored.recipient_channel_id,
        recipient_address: stored
            .recipient_address
            .clone()
            .unwrap_or_else(|| recipient.address.clone()),
        artifact_id: stored.artifact_id.unwrap_or(artifact.artifact_id),
        content_hash: artifact.content_hash,
        job_id: enqueued.job_id,
        provider_message_key: stored.provider_message_key,
    })
}

/// Requeue a dead-lettered intent — fresh generation, same everything
/// else (handler body, inside `uow::execute`).
pub async fn requeue(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RequeueSpec,
) -> Result<RequeueOutcome, DeliveryError> {
    let entity_id = inv.context.entity_id();
    let intent = rows::get_intent_for_update(tx, &entity_id, &spec.intent_id)
        .await?
        .ok_or_else(|| DeliveryError::not_found("delivery_intent", spec.intent_id))?;
    if intent.status != IntentState::Dead {
        return Err(DeliveryError::forbidden("intent_not_dead"));
    }
    if preferences::blocked(tx, &intent.party_id, Scope::All).await? {
        return Err(DeliveryError::forbidden("recipient_opted_out"));
    }
    if outbound::pins(tx).await? {
        let signer = outbound::ready()?;
        match outbound::check(tx, &ctx.tenant_id(), &intent.intent_id).await? {
            outbound::Check::Send(_) => {}
            // Queued before messages were pinned: it gets one now.
            outbound::Check::Unpinned => {
                let content = &Content::Document;
                let (intent_id, header_id) = (&intent.intent_id, &intent.header_id);
                outbound::pin(tx, inv, &signer, intent_id, header_id, content).await?;
            }
            outbound::Check::Stop(reason) | outbound::Check::Withdraw(reason) => {
                return Err(DeliveryError::forbidden(reason))
            }
        }
    }
    let new_seq = intent.enqueue_seq + 1;
    rows::mark_requeued(tx, &intent, new_seq).await?;
    let enqueued = queue::enqueue(
        tx,
        &ctx.tenant_id(),
        &NewJob {
            handler: DELIVER_HANDLER.to_string(),
            handler_version: DELIVER_HANDLER_VERSION,
            dedupe_key: digest::job_dedupe_key(&intent.intent_id, new_seq),
            input: serde_json::json!({
                "intent_id": intent.intent_id.to_string(),
                "entity_id": entity_id.to_string(),
            }),
            entity_id,
            book_id: None,
            command_id: Some(inv.command_id),
            effect_id: None,
            due_at: None,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            correlation_id: inv.context.correlation_id().map(str::to_string),
            causation_id: inv.context.causation_id().map(str::to_string),
        },
    )
    .await
    .map_err(DeliveryError::from)?;
    Ok(RequeueOutcome {
        intent_id: intent.intent_id,
        enqueue_seq: new_seq,
        job_id: enqueued.job_id,
    })
}

/// The delivered receipt staged through the outbox — dedupes on
/// `(entity, event_key)`, so a replayed finalize records it once.
/// Called inside the worker's fenced finalize tx.
pub async fn stage_receipt(
    tx: &DatabaseTransaction,
    job_id: &Uuid,
    intent: &DeliveryIntent,
    receipt: &SendReceipt,
) -> Result<Uuid, DeliveryError> {
    outbox::stage(
        tx,
        &outbox::NewOutboxEvent {
            event_key: digest::receipt_event_key(&intent.intent_id),
            event_type: RECEIPT_EVENT_TYPE.to_string(),
            contract_version: RECEIPT_EVENT_VERSION,
            command_id: None,
            effect_id: None,
            entity_id: intent.entity_id,
            aggregate_kind: Some("DELIVERY_INTENT".to_string()),
            aggregate_id: Some(intent.intent_id),
            aggregate_version: Some(intent.row_version),
            payload: serde_json::json!({
                "intent_id": intent.intent_id.to_string(),
                "header_id": intent.header_id.to_string(),
                "document_kind": intent.document_kind,
                "document_number": intent.document_number,
                "channel": intent.channel.as_str(),
                "recipient_channel_id": intent.recipient_channel_id.map(|u| u.to_string()),
                "recipient_address": intent.recipient_address,
                "provider_message_key": intent.provider_message_key,
                "provider_ref": receipt.provider_ref,
                "deduplicated": receipt.deduplicated,
                "job_id": job_id.to_string(),
                "delivered_at": now_rfc3339(),
            }),
            payload_ref: None,
            available_at: None,
            channels: vec![RECEIPTS_CHANNEL.to_string()],
            max_attempts: DEFAULT_MAX_ATTEMPTS,
        },
    )
    .await
    .map_err(DeliveryError::from)
}
