//! The delivery worker pass (handoff §7.2 discipline applied to
//! sends): claim tx commits the lease → prepare tx pins the message →
//! `adapter.send` runs OUTSIDE any transaction → a fenced finalize tx
//! records the outcome atomically (attempt row + intent stamp + outbox
//! receipt + job finalize).
//!
//! Exactly-once, argued by construction:
//! - a crash anywhere leaves a durable, reclaimable lease — never a
//!   lost intent;
//! - `provider_message_key` dedupes resends at the adapter boundary, so
//!   a re-leased attempt answers the recorded receipt instead of
//!   double-sending;
//! - the finalize tx is atomic: either the whole outcome (SENT
//!   attempt + DELIVERED intent + receipt event + SUCCEEDED job)
//!   lands or none does — partial evidence cannot survive a crash;
//! - a second finalize for an already-DELIVERED intent short-circuits
//!   to `queue::complete` — the outbox `event_key` UNIQUE keeps the
//!   receipt a single record even if staging replays.

use std::future::Future;
use std::pin::Pin;

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{open_routing_target, ResolvedExecutionContext};
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::DocumentStatus;
use crate::finance::jobs::queue;
use crate::finance::jobs::types::{
    ClaimSpec, Failure, FailureClass, FinalizeKind, JobRow, RunReport,
};

use crate::finance::documents_out::outbound;

use super::adapter::DeliveryAdapter;
use super::error::DeliveryError;
use super::intents;
use super::recipients;
use super::render;
use super::rows;
use super::types::*;

/// What `prepare` resolved for a claimed job.
enum Prepared {
    /// Ready to send — the pinned message for the adapter (boxed:
    /// the enum stays small because `Fail` is a fraction of its size).
    Send(Box<OutboundMessage>),
    /// The intent already delivered — finalize completes the job with
    /// no send (replay under a committed outcome).
    AlreadyDelivered { intent_id: Uuid },
    /// The customer asked for no email, or no longer owes what a reminder is
    /// about: the intent is cancelled and the job ends, with nothing to decide.
    Withdrawn { intent_id: Uuid },
    /// The job cannot proceed — classified failure for `queue::fail`.
    Fail(Failure),
}

fn delivery_failure(e: &DeliveryError) -> Failure {
    let class = match e.code() {
        "DEPENDENCY_UNAVAILABLE" | "RETRYABLE_CONFLICT" => FailureClass::Retryable,
        _ => FailureClass::Permanent,
    };
    Failure {
        class,
        code: e.code().to_string(),
        reason: e.reason().to_string(),
    }
}

/// Domain errors inside a finalize tx keep their 17-code identity —
/// `JobsError::new` takes the same triple, no vocabulary is lost.
fn to_jobs(e: DeliveryError) -> crate::finance::jobs::error::JobsError {
    crate::finance::jobs::error::JobsError::new(e.code(), e.reason().to_string(), e.next_action())
}

fn permanent(reason: impl Into<String>) -> Failure {
    Failure {
        class: FailureClass::Permanent,
        code: "FORBIDDEN".to_string(),
        reason: reason.into(),
    }
}

/// Build the pinned [`OutboundMessage`] for a claimed job — reads the
/// intent and (self-healing) any facts the dispatch normally pins:
/// missing recipient re-resolves once, missing artifact re-renders
/// (content-addressed — a no-op write when the bytes already exist).
/// The prepare tx commits before the send, so a mid-send crash replays
/// this deterministically.
async fn prepare(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    job: &JobRow,
    customer_facing: bool,
) -> Result<Prepared, DeliveryError> {
    if job.handler != DELIVER_HANDLER || job.handler_version != DELIVER_HANDLER_VERSION {
        return Ok(Prepared::Fail(permanent("handler_mismatch")));
    }
    let intent_id: Uuid = job
        .input
        .get("intent_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| DeliveryError::dependency("job_input_shape"))?;
    let Some(mut intent) = rows::get_intent_for_update(tx, &job.entity_id, &intent_id).await?
    else {
        return Ok(Prepared::Fail(permanent("intent_missing")));
    };
    match intent.status {
        IntentState::Delivered => {
            return Ok(Prepared::AlreadyDelivered {
                intent_id: intent.intent_id,
            })
        }
        IntentState::Queued => {}
        _ => return Ok(Prepared::Fail(permanent("intent_state"))),
    }
    let header = doc_rows::get_header(tx, &job.entity_id, &intent.header_id)
        .await?
        .ok_or_else(|| DeliveryError::dependency("header_missing"))?;
    if header.status != DocumentStatus::Issued {
        // A voided document must not still send — permanent stop.
        return Ok(Prepared::Fail(permanent("document_state")));
    }
    let message = match outbound::check(tx, &ctx.tenant_id(), &intent.intent_id).await? {
        outbound::Check::Send(ready) => Some(ready),
        outbound::Check::Unpinned if customer_facing => {
            return Ok(Prepared::Fail(permanent("content_not_pinned")));
        }
        outbound::Check::Unpinned => None,
        outbound::Check::Stop(reason) => return Ok(Prepared::Fail(permanent(reason))),
        outbound::Check::Withdraw(reason) => {
            rows::mark_cancelled(tx, &intent, reason).await?;
            return Ok(Prepared::Withdrawn { intent_id });
        }
    };
    if intent.recipient_address.is_none() {
        // Self-heal: resolve once and pin (write-once — the row's guard
        // lets NULL become a value, never a value become another).
        let resolved = recipients::resolve(
            tx,
            &job.entity_id,
            &intent.party_id,
            intent.channel,
            intent.recipient_channel_id.as_ref(),
        )
        .await?;
        rows::heal_recipient(
            tx,
            &job.entity_id,
            &intent.intent_id,
            &resolved.contact_channel_id,
            &resolved.address,
        )
        .await?;
        intent.recipient_channel_id = Some(resolved.contact_channel_id);
        intent.recipient_address = Some(resolved.address);
    }
    let recipient_address = intent
        .recipient_address
        .clone()
        .ok_or_else(|| DeliveryError::dependency("recipient_unset"))?;
    let (_digest, snapshot) =
        intents::load_verified_snapshot(tx, &job.entity_id, &intent.header_id).await?;
    let artifact = match intent.artifact_id {
        Some(id) => rows::get_artifact(tx, &job.entity_id, &id)
            .await?
            .ok_or_else(|| DeliveryError::dependency("artifact_missing"))?,
        None => {
            // Self-heal: render + pin (content-addressed insert dedupes).
            let created = intents::ensure_artifact(
                tx,
                ctx,
                &header,
                &snapshot,
                &intent.snapshot_digest,
                DEFAULT_LOCALE,
                &job.job_id,
            )
            .await?;
            rows::pin_artifact(tx, &job.entity_id, &intent.intent_id, &created.artifact_id).await?;
            intent.artifact_id = Some(created.artifact_id);
            created
        }
    };
    // The pinned email when there is one, else the artifact (fakes only).
    let (subject, body_mime, body, content_hash) = match message {
        Some(m) => (m.subject, RENDER_MIME.to_string(), m.html, m.sha256),
        None => (
            render::subject_for(&intent.document_kind, &intent.document_number),
            artifact.mime_type.clone(),
            artifact.body.clone(),
            artifact.content_hash.clone(),
        ),
    };
    Ok(Prepared::Send(Box::new(OutboundMessage {
        intent_id: intent.intent_id,
        header_id: intent.header_id,
        entity_id: job.entity_id,
        document_kind: intent.document_kind.clone(),
        document_number: intent.document_number.clone(),
        provider_message_key: intent.provider_message_key.clone(),
        channel: intent.channel,
        recipient_address,
        subject,
        body_mime,
        body,
        artifact_id: artifact.artifact_id,
        content_hash,
        attempt_no: job.attempts + 1,
    })))
}

/// The fenced finalize for a send — one atomic tx recording the attempt
/// row, the intent stamp, the outbox receipt (success only), and the
/// job's own finalize. Returns `Err(lease_lost)`-shaped errors verbatim
/// for the caller's tally.
async fn finalize_sent(
    tx: &DatabaseTransaction,
    job: &JobRow,
    lease: &crate::finance::jobs::types::Lease,
    msg: &OutboundMessage,
    receipt: &SendReceipt,
) -> Result<FinalizeKind, crate::finance::jobs::error::JobsError> {
    let intent = rows::get_intent(tx, &job.entity_id, &msg.intent_id)
        .await
        .map_err(to_jobs)?
        .ok_or_else(|| crate::finance::jobs::error::JobsError::dependency("intent_missing"))?;
    if intent.status != IntentState::Delivered {
        rows::insert_attempt(
            tx,
            &DeliveryAttempt {
                attempt_id: super::digest::attempt_identity(
                    &msg.intent_id,
                    &job.job_id,
                    msg.attempt_no,
                ),
                intent_id: msg.intent_id,
                entity_id: job.entity_id,
                job_id: job.job_id,
                attempt_no: msg.attempt_no,
                artifact_id: Some(msg.artifact_id),
                recipient_address: Some(msg.recipient_address.clone()),
                provider_message_key: msg.provider_message_key.clone(),
                outcome: AttemptOutcome::Sent,
                failure_code: None,
                failure_reason: None,
                provider_ref: receipt.provider_ref.clone(),
                deduplicated: receipt.deduplicated,
                started_at: None,
                created_at: None,
            },
        )
        .await
        .map_err(to_jobs)?;
        rows::mark_delivered(
            tx,
            &job.entity_id,
            &msg.intent_id,
            &serde_json::json!({
                "provider_ref": receipt.provider_ref,
                "provider_message_key": msg.provider_message_key,
                "deduplicated": receipt.deduplicated,
                "artifact_id": msg.artifact_id.to_string(),
                "content_hash": msg.content_hash,
            }),
        )
        .await
        .map_err(to_jobs)?;
        intents::stage_receipt(tx, &job.job_id, &intent, receipt)
            .await
            .map_err(to_jobs)?;
    }
    queue::complete(
        tx,
        job.job_id,
        lease,
        serde_json::json!({
            "intent_id": msg.intent_id.to_string(),
            "document_number": msg.document_number,
            "provider_message_key": msg.provider_message_key,
            "provider_ref": receipt.provider_ref,
            "deduplicated": receipt.deduplicated,
        }),
    )
    .await
}

/// The fenced finalize for a classified failure — `queue::fail` decides
/// retry-vs-dead-letter; the same tx writes the attempt evidence and
/// stamps the intent (DEAD with its dead-letter link on the terminal
/// path).
async fn finalize_failed(
    tx: &DatabaseTransaction,
    job: &JobRow,
    lease: &crate::finance::jobs::types::Lease,
    failure: &Failure,
    attempt: Option<&OutboundMessage>,
) -> Result<FinalizeKind, crate::finance::jobs::error::JobsError> {
    let kind = queue::fail(tx, job.job_id, lease, failure).await?;
    let terminal = matches!(kind, FinalizeKind::DeadLettered);
    let dead_letter_id = if terminal {
        rows::dead_letter_for_job(tx, &job.job_id)
            .await
            .map_err(to_jobs)?
    } else {
        None
    };
    let intent_id: Option<Uuid> = job
        .input
        .get("intent_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let intent = match intent_id {
        Some(id) => rows::get_intent(tx, &job.entity_id, &id)
            .await
            .map_err(to_jobs)?,
        None => None,
    };
    // The intent stamp is conditional on the row existing — a job whose
    // intent vanished still finalizes (its dead-letter explains itself),
    // it just leaves no intent-side evidence.
    if let (Some(intent_id), Some(intent)) = (intent_id, intent) {
        if intent.status != IntentState::Queued {
            return Ok(kind);
        }
        let outcome = match failure.class {
            FailureClass::Retryable => AttemptOutcome::FailedRetryable,
            FailureClass::Permanent => AttemptOutcome::FailedPermanent,
        };
        rows::insert_attempt(
            tx,
            &DeliveryAttempt {
                attempt_id: super::digest::attempt_identity(
                    &intent_id,
                    &job.job_id,
                    job.attempts + 1,
                ),
                intent_id,
                entity_id: job.entity_id,
                job_id: job.job_id,
                attempt_no: job.attempts + 1,
                artifact_id: attempt.map(|m| m.artifact_id),
                recipient_address: attempt.map(|m| m.recipient_address.clone()),
                provider_message_key: attempt
                    .map(|m| m.provider_message_key.clone())
                    .unwrap_or_else(|| super::digest::provider_message_key(&intent_id)),
                outcome,
                failure_code: Some(failure.code.clone()),
                failure_reason: Some(failure.reason.clone()),
                provider_ref: None,
                deduplicated: false,
                started_at: None,
                created_at: None,
            },
        )
        .await
        .map_err(to_jobs)?;
        rows::mark_attempt_failed(
            tx,
            &job.entity_id,
            &intent_id,
            terminal,
            dead_letter_id.as_ref(),
            failure,
        )
        .await
        .map_err(to_jobs)?;
    }
    Ok(kind)
}

fn is_lease_lost(e: &crate::finance::jobs::error::JobsError) -> bool {
    e.code() == "VERSION_CONFLICT" && e.reason().starts_with("lease_lost")
}

fn tally(report: &mut RunReport, kind: FinalizeKind) {
    match kind {
        FinalizeKind::Succeeded => report.completed += 1,
        FinalizeKind::RetryScheduled => report.retried += 1,
        FinalizeKind::DeadLettered => report.dead_lettered += 1,
        FinalizeKind::Cancelled => report.rejected += 1,
        FinalizeKind::Parked => report.parked += 1,
    }
}

async fn with_tenant<T, F>(registry: &DbRegistry, target: &Target, f: F) -> Result<T, DeliveryError>
where
    T: 'static,
    F: for<'c> FnOnce(
        &'c DatabaseTransaction,
    ) -> Pin<Box<dyn Future<Output = Result<T, DeliveryError>> + Send + 'c>>,
{
    routing::with_tenant_connection(registry, target.clone(), f).await
}

/// One pass over the delivery queue: claim → prepare → send → finalize.
/// The adapter boundary sits between the two transactions — per the
/// contract, no provider call ever runs inside a DB transaction.
pub async fn deliver_once(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    adapter: &dyn DeliveryAdapter,
    spec: &ClaimSpec,
) -> Result<RunReport, DeliveryError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let mut report = RunReport::default();

    let jobs = {
        let spec = spec.clone();
        with_tenant(registry, &target, move |tx| {
            Box::pin(async move {
                rows::claim_delivery_jobs(tx, &spec)
                    .await
                    .map_err(DeliveryError::from)
            })
        })
        .await?
    };
    report.claimed = jobs.len();

    for job in jobs {
        let lease = job.lease(spec.lease_ms);
        let job_id = job.job_id;
        // A typed domain failure during prepare finalizes THIS job (the
        // failure is classified — the job still retries or dead-letters);
        // only a finalize-level error aborts the pass. An infra-level
        // prepare failure (broken tx) surfaces from the finalize tx too.
        let prepared = {
            let job = job.clone();
            let ctx = ctx.clone();
            let customer_facing = adapter.customer_facing();
            match with_tenant(registry, &target, move |tx| {
                Box::pin(async move { prepare(tx, &ctx, &job, customer_facing).await })
            })
            .await
            {
                Ok(p) => p,
                Err(e) => Prepared::Fail(delivery_failure(&e)),
            }
        };
        match prepared {
            Prepared::AlreadyDelivered { intent_id } | Prepared::Withdrawn { intent_id } => {
                let delivered = matches!(prepared, Prepared::AlreadyDelivered { .. });
                let res = routing::with_tenant_connection(registry, target.clone(), move |tx| {
                    Box::pin(async move {
                        queue::complete(
                            tx,
                            job_id,
                            &lease,
                            serde_json::json!({
                                "intent_id": intent_id.to_string(),
                                "already_delivered": delivered,
                            }),
                        )
                        .await
                    })
                })
                .await;
                match res {
                    Ok(kind) => tally(&mut report, kind),
                    Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
                    Err(e) => return Err(DeliveryError::from(e)),
                }
            }
            Prepared::Fail(failure) => {
                let res = routing::with_tenant_connection(registry, target.clone(), move |tx| {
                    Box::pin(async move { finalize_failed(tx, &job, &lease, &failure, None).await })
                })
                .await;
                match res {
                    Ok(kind) => tally(&mut report, kind),
                    Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
                    Err(e) => return Err(DeliveryError::from(e)),
                }
            }
            Prepared::Send(msg) => match adapter.send(&msg).await {
                Ok(receipt) => {
                    let msg = *msg;
                    let msg2 = msg.clone();
                    let res =
                        routing::with_tenant_connection(registry, target.clone(), move |tx| {
                            Box::pin(async move {
                                finalize_sent(tx, &job, &lease, &msg2, &receipt).await
                            })
                        })
                        .await;
                    match res {
                        Ok(kind) => tally(&mut report, kind),
                        Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
                        Err(e) => return Err(DeliveryError::from(e)),
                    }
                }
                Err(failure) => {
                    let res =
                        routing::with_tenant_connection(registry, target.clone(), move |tx| {
                            Box::pin(async move {
                                finalize_failed(tx, &job, &lease, &failure, Some(&msg)).await
                            })
                        })
                        .await;
                    match res {
                        Ok(kind) => tally(&mut report, kind),
                        Err(e) if is_lease_lost(&e) => report.lease_lost += 1,
                        Err(e) => return Err(DeliveryError::from(e)),
                    }
                }
            },
        }
    }
    Ok(report)
}
