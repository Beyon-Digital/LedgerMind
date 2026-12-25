//! Row access for the delivery tables + the handler-scoped job claim.
//! All statements run under the tenant `SET LOCAL search_path` —
//! names are intentionally unqualified.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::error::DeliveryError;
use super::rowutil::{opt_json, opt_str, opt_uuid, req_i32, req_i64, req_str, req_uuid, stmt, ts};
use super::types::*;
use crate::finance::jobs::error::JobsError;
use crate::finance::jobs::types::{ClaimSpec, JobRow};

// ---------------------------------------------------------------------------
// issued snapshot (read-only — the render source)
// ---------------------------------------------------------------------------

/// Read the frozen snapshot `(digest, canonical payload)` for an issued
/// header. `payload` is TEXT — byte order is part of the digest contract.
pub async fn get_snapshot(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<Option<(String, String)>, DeliveryError> {
    let row = tx
        .query_one(stmt(
            "SELECT snapshot_digest, payload FROM commercial_document_snapshots \
             WHERE header_id = $1::uuid AND entity_id = $2::uuid",
            vec![header_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    match row {
        Some(r) => Ok(Some((
            req_str(&r, "snapshot_digest")?,
            req_str(&r, "payload")?,
        ))),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// delivery_render_artifacts
// ---------------------------------------------------------------------------

const ARTIFACT_COLS: &str = "artifact_id::text AS artifact_id, \
 entity_id::text AS entity_id, header_id::text AS header_id, document_kind, \
 document_number, snapshot_digest, render_template, template_version::text AS template_version, \
 locale, mime_type, content_hash, body, evidence_id::text AS evidence_id, \
 created_command_id::text AS created_command_id, created_at";

fn decode_artifact(row: &sea_orm::QueryResult) -> Result<RenderArtifact, DeliveryError> {
    Ok(RenderArtifact {
        artifact_id: req_uuid(row, "artifact_id")?,
        entity_id: req_uuid(row, "entity_id")?,
        header_id: req_uuid(row, "header_id")?,
        document_kind: req_str(row, "document_kind")?,
        document_number: req_str(row, "document_number")?,
        snapshot_digest: req_str(row, "snapshot_digest")?,
        render_template: req_str(row, "render_template")?,
        template_version: req_i32(row, "template_version")?,
        locale: req_str(row, "locale")?,
        mime_type: req_str(row, "mime_type")?,
        content_hash: req_str(row, "content_hash")?,
        body: req_str(row, "body")?,
        evidence_id: req_uuid(row, "evidence_id")?,
        created_command_id: opt_uuid(row, "created_command_id")?,
        created_at: ts(row, "created_at"),
    })
}

pub async fn get_artifact(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    artifact_id: &Uuid,
) -> Result<Option<RenderArtifact>, DeliveryError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {ARTIFACT_COLS} FROM delivery_render_artifacts \
                 WHERE artifact_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![artifact_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    row.map(|r| decode_artifact(&r)).transpose()
}

/// Lookup by content address — the `(entity_id, render_template,
/// template_version, locale, content_hash)` UNIQUE.
pub async fn get_artifact_by_identity(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    render_template: &str,
    template_version: i32,
    locale: &str,
    content_hash: &str,
) -> Result<Option<RenderArtifact>, DeliveryError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {ARTIFACT_COLS} FROM delivery_render_artifacts \
                 WHERE entity_id = $1::uuid AND render_template = $2 \
                 AND template_version = $3 AND locale = $4 AND content_hash = $5"
            ),
            vec![
                entity_id.to_string().into(),
                render_template.into(),
                template_version.into(),
                locale.into(),
                content_hash.into(),
            ],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    row.map(|r| decode_artifact(&r)).transpose()
}

/// Insert an artifact — `true` when this call wrote the row, `false`
/// when the content-addressed identity already existed (the caller then
/// re-reads the stored row: byte-identical render ⇒ same identity).
#[allow(clippy::too_many_arguments)]
pub async fn insert_artifact(
    tx: &DatabaseTransaction,
    artifact: &RenderArtifact,
) -> Result<bool, DeliveryError> {
    let res = tx
        .execute(stmt(
            "INSERT INTO delivery_render_artifacts \
             (artifact_id, entity_id, header_id, document_kind, document_number, \
              snapshot_digest, render_template, template_version, locale, mime_type, \
              content_hash, body, evidence_id, created_command_id) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::char(64), $7, $8, $9, \
                     $10, $11::char(64), $12, $13::uuid, $14::uuid) \
             ON CONFLICT (entity_id, render_template, template_version, locale, content_hash) \
             DO NOTHING",
            vec![
                artifact.artifact_id.to_string().into(),
                artifact.entity_id.to_string().into(),
                artifact.header_id.to_string().into(),
                artifact.document_kind.clone().into(),
                artifact.document_number.clone().into(),
                artifact.snapshot_digest.clone().into(),
                artifact.render_template.clone().into(),
                artifact.template_version.into(),
                artifact.locale.clone().into(),
                artifact.mime_type.clone().into(),
                artifact.content_hash.clone().into(),
                artifact.body.clone().into(),
                artifact.evidence_id.to_string().into(),
                artifact.created_command_id.map(|u| u.to_string()).into(),
            ],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    Ok(res.rows_affected() == 1)
}

// ---------------------------------------------------------------------------
// delivery_intents
// ---------------------------------------------------------------------------

const INTENT_COLS: &str = "intent_id::text AS intent_id, \
 entity_id::text AS entity_id, header_id::text AS header_id, document_kind, \
 document_number, snapshot_digest, channel, party_id::text AS party_id, \
 recipient_channel_id::text AS recipient_channel_id, recipient_address, \
 artifact_id::text AS artifact_id, status, dedupe_key, provider_message_key, \
 enqueue_seq::text AS enqueue_seq, attempt_count::text AS attempt_count, \
 last_error_code, last_error_reason, delivered_at, delivery_receipt::text AS delivery_receipt, \
 dead_letter_id::text AS dead_letter_id, created_command_id::text AS created_command_id, \
 created_by_kind, created_by_id, created_at, updated_at, row_version::text AS row_version";

fn decode_intent(row: &sea_orm::QueryResult) -> Result<DeliveryIntent, DeliveryError> {
    Ok(DeliveryIntent {
        intent_id: req_uuid(row, "intent_id")?,
        entity_id: req_uuid(row, "entity_id")?,
        header_id: req_uuid(row, "header_id")?,
        document_kind: req_str(row, "document_kind")?,
        document_number: req_str(row, "document_number")?,
        snapshot_digest: req_str(row, "snapshot_digest")?,
        channel: DeliveryChannel::parse(&req_str(row, "channel")?)
            .ok_or_else(|| DeliveryError::dependency("channel_decode"))?,
        party_id: req_uuid(row, "party_id")?,
        recipient_channel_id: opt_uuid(row, "recipient_channel_id")?,
        recipient_address: opt_str(row, "recipient_address")?,
        artifact_id: opt_uuid(row, "artifact_id")?,
        status: IntentState::parse(&req_str(row, "status")?)
            .ok_or_else(|| DeliveryError::dependency("intent_state_decode"))?,
        dedupe_key: req_str(row, "dedupe_key")?,
        provider_message_key: req_str(row, "provider_message_key")?,
        enqueue_seq: req_i32(row, "enqueue_seq")?,
        attempt_count: req_i64(row, "attempt_count")?,
        last_error_code: opt_str(row, "last_error_code")?,
        last_error_reason: opt_str(row, "last_error_reason")?,
        delivered_at: ts(row, "delivered_at"),
        delivery_receipt: opt_json(row, "delivery_receipt")?,
        dead_letter_id: opt_uuid(row, "dead_letter_id")?,
        created_command_id: req_uuid(row, "created_command_id")?,
        created_by_kind: req_str(row, "created_by_kind")?,
        created_by_id: req_str(row, "created_by_id")?,
        created_at: ts(row, "created_at"),
        updated_at: ts(row, "updated_at"),
        row_version: req_i64(row, "row_version")?,
    })
}

pub async fn get_intent(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    intent_id: &Uuid,
) -> Result<Option<DeliveryIntent>, DeliveryError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {INTENT_COLS} FROM delivery_intents \
                 WHERE intent_id = $1::uuid AND entity_id = $2::uuid"
            ),
            vec![intent_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    row.map(|r| decode_intent(&r)).transpose()
}

pub async fn get_intent_by_dedupe(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    dedupe_key: &str,
) -> Result<Option<DeliveryIntent>, DeliveryError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {INTENT_COLS} FROM delivery_intents \
                 WHERE entity_id = $1::uuid AND dedupe_key = $2"
            ),
            vec![entity_id.to_string().into(), dedupe_key.into()],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    row.map(|r| decode_intent(&r)).transpose()
}

pub async fn get_intent_for_update(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    intent_id: &Uuid,
) -> Result<Option<DeliveryIntent>, DeliveryError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {INTENT_COLS} FROM delivery_intents \
                 WHERE intent_id = $1::uuid AND entity_id = $2::uuid FOR UPDATE"
            ),
            vec![intent_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    row.map(|r| decode_intent(&r)).transpose()
}

/// Insert the intent — `false` when `(entity_id, dedupe_key)` already
/// exists (the caller re-reads; the dedupe identity makes replay safe).
#[allow(clippy::too_many_arguments)]
pub async fn insert_intent(
    tx: &DatabaseTransaction,
    intent: &DeliveryIntent,
) -> Result<bool, DeliveryError> {
    let res = tx
        .execute(stmt(
            "INSERT INTO delivery_intents \
             (intent_id, entity_id, header_id, document_kind, document_number, \
              snapshot_digest, channel, party_id, recipient_channel_id, \
              recipient_address, artifact_id, status, dedupe_key, \
              provider_message_key, enqueue_seq, created_command_id, \
              created_by_kind, created_by_id) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6::char(64), $7, \
                     $8::uuid, $9::uuid, $10, $11::uuid, $12, $13, $14, $15, \
                     $16::uuid, $17, $18) \
             ON CONFLICT (entity_id, dedupe_key) DO NOTHING",
            vec![
                intent.intent_id.to_string().into(),
                intent.entity_id.to_string().into(),
                intent.header_id.to_string().into(),
                intent.document_kind.clone().into(),
                intent.document_number.clone().into(),
                intent.snapshot_digest.clone().into(),
                intent.channel.as_str().into(),
                intent.party_id.to_string().into(),
                intent.recipient_channel_id.map(|u| u.to_string()).into(),
                intent.recipient_address.clone().into(),
                intent.artifact_id.map(|u| u.to_string()).into(),
                intent.status.as_str().into(),
                intent.dedupe_key.clone().into(),
                intent.provider_message_key.clone().into(),
                intent.enqueue_seq.into(),
                intent.created_command_id.to_string().into(),
                intent.created_by_kind.clone().into(),
                intent.created_by_id.clone().into(),
            ],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    Ok(res.rows_affected() == 1)
}

/// Bind the rendered artifact onto the intent (worker self-heal path —
/// dispatch normally pins it).
pub async fn pin_artifact(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    intent_id: &Uuid,
    artifact_id: &Uuid,
) -> Result<(), DeliveryError> {
    let res = tx
        .execute(stmt(
            "UPDATE delivery_intents SET artifact_id = $3::uuid, \
             updated_at = NOW(), row_version = row_version + 1 \
             WHERE intent_id = $1::uuid AND entity_id = $2::uuid \
               AND artifact_id IS NULL AND status = 'QUEUED'",
            vec![
                intent_id.to_string().into(),
                entity_id.to_string().into(),
                artifact_id.to_string().into(),
            ],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DeliveryError::version_conflict(
            "delivery_intent",
            intent_id,
        ));
    }
    Ok(())
}

/// Terminal success — QUEUED → DELIVERED with the provider receipt. The
/// `status = 'QUEUED'` gate makes a double-finalize a typed conflict,
/// never an overwrite.
pub async fn mark_delivered(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    intent_id: &Uuid,
    receipt: &serde_json::Value,
) -> Result<(), DeliveryError> {
    let res = tx
        .execute(stmt(
            "UPDATE delivery_intents SET \
               status = 'DELIVERED', delivered_at = NOW(), \
               delivery_receipt = $3::jsonb, attempt_count = attempt_count + 1, \
               last_error_code = NULL, last_error_reason = NULL, \
               updated_at = NOW(), row_version = row_version + 1 \
             WHERE intent_id = $1::uuid AND entity_id = $2::uuid AND status = 'QUEUED'",
            vec![
                intent_id.to_string().into(),
                entity_id.to_string().into(),
                receipt.to_string().into(),
            ],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DeliveryError::version_conflict(
            "delivery_intent",
            intent_id,
        ));
    }
    Ok(())
}

/// Record a failed attempt — `terminal` (the job dead-lettered) flips
/// the intent DEAD and stores the dead-letter link; otherwise the intent
/// stays QUEUED and the job's own backoff governs the next claim.
pub async fn mark_attempt_failed(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    intent_id: &Uuid,
    terminal: bool,
    dead_letter_id: Option<&Uuid>,
    failure: &crate::finance::jobs::types::Failure,
) -> Result<(), DeliveryError> {
    let res = tx
        .execute(stmt(
            "UPDATE delivery_intents SET \
               last_error_code = $3, last_error_reason = $4, \
               attempt_count = attempt_count + 1, \
               status = CASE WHEN $5 THEN 'DEAD' ELSE status END, \
               dead_letter_id = COALESCE($6::uuid, dead_letter_id), \
               updated_at = NOW(), row_version = row_version + 1 \
             WHERE intent_id = $1::uuid AND entity_id = $2::uuid AND status = 'QUEUED'",
            vec![
                intent_id.to_string().into(),
                entity_id.to_string().into(),
                failure.code.clone().into(),
                truncate(&failure.reason, 255).into(),
                terminal.into(),
                dead_letter_id.map(|u| u.to_string()).into(),
            ],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DeliveryError::version_conflict(
            "delivery_intent",
            intent_id,
        ));
    }
    Ok(())
}

/// Self-heal a NULL recipient — write-once semantics mean NULL may
/// become a value (never a value become another value), so the guard
/// below stays honest.
pub async fn heal_recipient(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    intent_id: &Uuid,
    contact_channel_id: &Uuid,
    address: &str,
) -> Result<(), DeliveryError> {
    let res = tx
        .execute(stmt(
            "UPDATE delivery_intents SET \
               recipient_channel_id = $3::uuid, recipient_address = $4, \
               updated_at = NOW(), row_version = row_version + 1 \
             WHERE intent_id = $1::uuid AND entity_id = $2::uuid \
               AND recipient_address IS NULL AND status = 'QUEUED'",
            vec![
                intent_id.to_string().into(),
                entity_id.to_string().into(),
                contact_channel_id.to_string().into(),
                address.into(),
            ],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DeliveryError::version_conflict(
            "delivery_intent",
            intent_id,
        ));
    }
    Ok(())
}

/// Withdraw a queued intent before it is sent — `QUEUED → CANCELLED`, with the
/// reason the delivery history shows.
pub async fn mark_cancelled(
    tx: &DatabaseTransaction,
    intent: &DeliveryIntent,
    reason: &str,
) -> Result<(), DeliveryError> {
    let res = tx
        .execute(stmt(
            "UPDATE delivery_intents SET status = 'CANCELLED', last_error_code = 'WITHDRAWN', \
               last_error_reason = $3, updated_at = NOW(), row_version = row_version + 1 \
             WHERE intent_id = $1::uuid AND entity_id = $2::uuid AND status = 'QUEUED'",
            vec![
                intent.intent_id.to_string().into(),
                intent.entity_id.to_string().into(),
                truncate(reason, 255).into(),
            ],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DeliveryError::version_conflict(
            "delivery_intent",
            intent.intent_id,
        ));
    }
    Ok(())
}

/// Requeue a dead-lettered intent — `DEAD → QUEUED` with a bumped
/// enqueue generation, fenced by `row_version` like every domain row.
pub async fn mark_requeued(
    tx: &DatabaseTransaction,
    intent: &DeliveryIntent,
    new_seq: i32,
) -> Result<(), DeliveryError> {
    let res = tx
        .execute(stmt(
            "UPDATE delivery_intents SET \
               status = 'QUEUED', enqueue_seq = $3, \
               updated_at = NOW(), row_version = row_version + 1 \
             WHERE intent_id = $1::uuid AND entity_id = $2::uuid \
               AND status = 'DEAD' AND row_version = $4",
            vec![
                intent.intent_id.to_string().into(),
                intent.entity_id.to_string().into(),
                new_seq.into(),
                intent.row_version.into(),
            ],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    if res.rows_affected() == 0 {
        return Err(DeliveryError::version_conflict(
            "delivery_intent",
            intent.intent_id,
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// delivery_attempts
// ---------------------------------------------------------------------------

const ATTEMPT_COLS: &str = "attempt_id::text AS attempt_id, \
 intent_id::text AS intent_id, entity_id::text AS entity_id, job_id::text AS job_id, \
 attempt_no::text AS attempt_no, artifact_id::text AS artifact_id, recipient_address, \
 provider_message_key, outcome, failure_code, failure_reason, provider_ref, deduplicated, \
 started_at, created_at";

fn decode_attempt(row: &sea_orm::QueryResult) -> Result<DeliveryAttempt, DeliveryError> {
    Ok(DeliveryAttempt {
        attempt_id: req_uuid(row, "attempt_id")?,
        intent_id: req_uuid(row, "intent_id")?,
        entity_id: req_uuid(row, "entity_id")?,
        job_id: req_uuid(row, "job_id")?,
        attempt_no: req_i32(row, "attempt_no")?,
        artifact_id: opt_uuid(row, "artifact_id")?,
        recipient_address: opt_str(row, "recipient_address")?,
        provider_message_key: req_str(row, "provider_message_key")?,
        outcome: AttemptOutcome::parse(&req_str(row, "outcome")?)
            .ok_or_else(|| DeliveryError::dependency("attempt_outcome_decode"))?,
        failure_code: opt_str(row, "failure_code")?,
        failure_reason: opt_str(row, "failure_reason")?,
        provider_ref: opt_str(row, "provider_ref")?,
        deduplicated: row.try_get("", "deduplicated").unwrap_or(false),
        started_at: ts(row, "started_at"),
        created_at: ts(row, "created_at"),
    })
}

/// Insert one attempt row — append-only evidence. `ON CONFLICT DO
/// NOTHING` on `(job_id, attempt_no)` keeps a double-finalize from
/// writing two records for one run.
#[allow(clippy::too_many_arguments)]
pub async fn insert_attempt(
    tx: &DatabaseTransaction,
    attempt: &DeliveryAttempt,
) -> Result<(), DeliveryError> {
    tx.execute(stmt(
        "INSERT INTO delivery_attempts \
         (attempt_id, intent_id, entity_id, job_id, attempt_no, artifact_id, \
          recipient_address, provider_message_key, outcome, failure_code, \
          failure_reason, provider_ref, deduplicated, started_at) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5, $6::uuid, $7, $8, \
                 $9, $10, $11, $12, $13, COALESCE($14::timestamptz, NOW())) \
         ON CONFLICT (job_id, attempt_no) DO NOTHING",
        vec![
            attempt.attempt_id.to_string().into(),
            attempt.intent_id.to_string().into(),
            attempt.entity_id.to_string().into(),
            attempt.job_id.to_string().into(),
            attempt.attempt_no.into(),
            attempt.artifact_id.map(|u| u.to_string()).into(),
            attempt.recipient_address.clone().into(),
            attempt.provider_message_key.clone().into(),
            attempt.outcome.as_str().into(),
            attempt.failure_code.clone().into(),
            attempt.failure_reason.clone().into(),
            attempt.provider_ref.clone().into(),
            attempt.deduplicated.into(),
            attempt.started_at.map(|t| t.to_rfc3339()).into(),
        ],
    ))
    .await
    .map_err(DeliveryError::storage)?;
    Ok(())
}

pub async fn list_attempts(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    intent_id: &Uuid,
) -> Result<Vec<DeliveryAttempt>, DeliveryError> {
    let rows = tx
        .query_all(stmt(
            &format!(
                "SELECT {ATTEMPT_COLS} FROM delivery_attempts \
                 WHERE intent_id = $1::uuid AND entity_id = $2::uuid \
                 ORDER BY attempt_no, job_id"
            ),
            vec![intent_id.to_string().into(), entity_id.to_string().into()],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    rows.iter().map(decode_attempt).collect()
}

/// The dead-letter a failed job produced — links the intent's terminal
/// stamp to the WorkItem-visible record.
pub async fn dead_letter_for_job(
    tx: &DatabaseTransaction,
    job_id: &Uuid,
) -> Result<Option<Uuid>, DeliveryError> {
    let row = tx
        .query_one(stmt(
            "SELECT dead_letter_id::text AS dead_letter_id FROM dead_letters \
             WHERE source_kind = 'JOB' AND source_id = $1::uuid",
            vec![job_id.to_string().into()],
        ))
        .await
        .map_err(DeliveryError::storage)?;
    row.map(|r| req_uuid(&r, "dead_letter_id")).transpose()
}

// ---------------------------------------------------------------------------
// handler-scoped job claim — same lease discipline as `jobs::queue::claim`
// restricted to this lane's handler so the worker never starves another
// queue's rows.
// ---------------------------------------------------------------------------

/// Claim up to `spec.limit` *delivery* jobs under lease, inside the
/// caller's short transaction — mirroring `queue::claim` byte-for-byte
/// except the eligibility predicate adds
/// `handler = DELIVER_HANDLER AND handler_version = DELIVER_HANDLER_VERSION`
/// and the inflight budget counts only this lane's leases.
pub async fn claim_delivery_jobs(
    tx: &DatabaseTransaction,
    spec: &ClaimSpec,
) -> Result<Vec<JobRow>, JobsError> {
    // Same bound checks as the substrate's `check_claim`.
    if spec.limit < 1 || spec.limit > crate::finance::jobs::types::MAX_CLAIM_BATCH {
        return Err(JobsError::forbidden("claim_limit_bounds"));
    }
    if spec.lease_ms < 0 || spec.lease_ms > crate::finance::jobs::types::MAX_LEASE_MS {
        return Err(JobsError::forbidden("lease_ms_bounds"));
    }
    if spec.max_inflight < 1 || spec.max_inflight > crate::finance::jobs::types::MAX_CLAIM_BATCH {
        return Err(JobsError::forbidden("max_inflight_bounds"));
    }
    if spec.worker.is_empty() || spec.worker.len() > crate::finance::jobs::types::MAX_NAME_LEN {
        return Err(JobsError::forbidden("worker_bounds"));
    }
    let live = tx
        .query_one(stmt(
            "SELECT COUNT(*)::text AS n FROM jobs \
             WHERE state = 'LEASED' AND lease_expiry > NOW() \
               AND handler = $1 AND handler_version = $2",
            vec![DELIVER_HANDLER.into(), DELIVER_HANDLER_VERSION.into()],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::dependency("inflight_count"))?;
    let live_n: i64 = live
        .try_get::<String>("", "n")
        .map_err(JobsError::storage)?
        .parse()
        .map_err(|_| JobsError::dependency("inflight_count_decode"))?;
    let budget = (spec.max_inflight - live_n).clamp(0, spec.limit);
    if budget == 0 {
        return Ok(vec![]);
    }
    let rows = tx
        .query_all(stmt(
            "WITH c AS (\
               SELECT job_id FROM jobs \
               WHERE handler = $4 AND handler_version = $5 \
                 AND ((state = 'QUEUED' AND due_at <= NOW() AND NOT cancel_requested) \
                  OR (state = 'LEASED' AND lease_expiry <= NOW())) \
               ORDER BY due_at, job_id \
               FOR UPDATE SKIP LOCKED LIMIT $1) \
             UPDATE jobs j SET \
               state = 'LEASED', lease_owner = $2, \
               lease_expiry = NOW() + ($3 || 'ms')::interval, \
               fencing = j.fencing + 1, updated_at = NOW() \
             FROM c WHERE j.job_id = c.job_id \
             RETURNING j.job_id::text AS job_id",
            vec![
                budget.into(),
                spec.worker.clone().into(),
                spec.lease_ms.to_string().into(),
                DELIVER_HANDLER.into(),
                DELIVER_HANDLER_VERSION.into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: Uuid = row
            .try_get::<String>("", "job_id")
            .map_err(JobsError::storage)?
            .parse()
            .map_err(|_| JobsError::dependency("job_id_decode"))?;
        out.push(
            crate::finance::jobs::queue::get(tx, id)
                .await?
                .ok_or_else(|| JobsError::dependency("claimed_job_vanished"))?,
        );
    }
    Ok(out)
}

fn truncate(raw: &str, max: usize) -> String {
    if raw.len() <= max {
        return raw.to_string();
    }
    let mut end = max;
    while !raw.is_char_boundary(end) {
        end -= 1;
    }
    raw[..end].to_string()
}

// ---------------------------------------------------------------------------
// spec token validation
// ---------------------------------------------------------------------------

/// `purpose` grammar: `[A-Z0-9_-]{1,32}` — bounded, printable, safe for
/// the dedupe key.
pub fn valid_purpose(raw: &str) -> Result<(), DeliveryError> {
    if raw.is_empty()
        || raw.len() > MAX_PURPOSE_LEN
        || !raw
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return Err(DeliveryError::forbidden("purpose_grammar"));
    }
    Ok(())
}

/// `locale` grammar: bounded BCP-47-ish tag — the artifact pins it.
pub fn valid_locale(raw: &str) -> Result<(), DeliveryError> {
    if raw.is_empty()
        || raw.len() > MAX_LOCALE_LEN
        || !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(DeliveryError::forbidden("locale_grammar"));
    }
    Ok(())
}
