//! Transactional inbox (handoff §7.1): durable dedupe of consumed connector
//! events. `record` linearizes on `UNIQUE (connector_id, external_event_id)`
//! — a replay under an existing id returns the stored row (and its receipt)
//! without re-processing; a digest mismatch under an existing id is a
//! security/error case, never an overwrite. `claim`/`complete`/`fail` carry
//! the same lease + fencing discipline as the job queue.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::JobsError;
use super::outbox::{backoff_ms, check_claim, check_token};
use super::rowutil::{self, opt_json, opt_str, opt_uuid, req_str, req_uuid, ts};
use super::types::{
    ClaimSpec, DeadLetterSource, Failure, FailureClass, FinalizeKind, InboxRow, InboxState, Lease,
    RecordOutcome, MAX_ATTEMPTS_CAP, MAX_JSON_BYTES, MAX_KEY_LEN, MAX_NAME_LEN,
};

/// One inbound connector event to record inside the caller's transaction.
#[derive(Debug, Clone)]
pub struct NewInboxMessage {
    /// The connector/subscription identity (server-side — never parsed
    /// from the external payload; §7.1).
    pub connector_id: String,
    /// The provider's event id — the dedupe half of the UNIQUE.
    pub external_event_id: String,
    /// The verified envelope (canonical-hashed). Bounded.
    pub payload: serde_json::Value,
    /// Safe external reference when the envelope lives elsewhere.
    pub payload_ref: Option<String>,
    /// The tenant-side handler this event feeds (allowlisted name).
    pub handler: Option<String>,
    /// Resolved scope — server-side mapping, never from the payload.
    pub entity_id: Option<Uuid>,
    pub correlation_id: Option<String>,
    pub max_attempts: i32,
}

/// Record one inbound event inside `tx` — the dedupe write.
///
/// - First sight of `(connector, event_id)` → row inserted `RECEIVED`.
/// - Replay under the same id + identical `envelope_hash` → `Duplicate`
///   with the stored row (processing receipt included — a replay of an
///   already-consumed event answers without re-executing).
/// - Same id + different digest → `IDEMPOTENCY_CONFLICT` — a
///   security/error case, never an overwrite (§7.1).
pub async fn record(
    tx: &DatabaseTransaction,
    new: &NewInboxMessage,
) -> Result<RecordOutcome, JobsError> {
    check_token(&new.connector_id, "connector_id", MAX_NAME_LEN)?;
    check_token(&new.external_event_id, "external_event_id", MAX_KEY_LEN)?;
    if let Some(h) = &new.handler {
        check_token(h, "handler", MAX_NAME_LEN)?;
    }
    if crate::finance::commands::digest::canonical_json(&new.payload).len() > MAX_JSON_BYTES {
        return Err(JobsError::forbidden("payload_size_bound"));
    }
    if let Some(r) = &new.payload_ref {
        if r.is_empty() || r.len() > 256 {
            return Err(JobsError::forbidden("payload_ref_bounds"));
        }
    }
    let message_id = digest::inbox_message_id(&new.connector_id, &new.external_event_id);
    let envelope_hash = digest::payload_digest(&new.payload);
    let inserted = tx
        .query_one(rowutil::stmt(
            "INSERT INTO inbox_messages \
             (message_id, connector_id, external_event_id, envelope_hash, payload, \
              payload_ref, handler, entity_id, correlation_id, max_attempts) \
             VALUES ($1::uuid, $2, $3, $4, $5::jsonb, $6, $7, $8::uuid, $9, $10) \
             ON CONFLICT (connector_id, external_event_id) DO NOTHING \
             RETURNING message_id::text AS message_id",
            vec![
                message_id.to_string().into(),
                new.connector_id.clone().into(),
                new.external_event_id.clone().into(),
                envelope_hash.clone().into(),
                new.payload.to_string().into(),
                new.payload_ref.clone().into(),
                new.handler.clone().into(),
                new.entity_id.map(|u| u.to_string()).into(),
                new.correlation_id.clone().into(),
                new.max_attempts.clamp(1, MAX_ATTEMPTS_CAP).into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    match inserted {
        Some(_) => {
            let row = get(tx, &new.connector_id, &new.external_event_id)
                .await?
                .ok_or_else(|| JobsError::dependency("inbox_row_vanished"))?;
            Ok(RecordOutcome::Recorded(row))
        }
        None => {
            let existing = get(tx, &new.connector_id, &new.external_event_id)
                .await?
                .ok_or_else(|| JobsError::dependency("inbox_row_vanished"))?;
            if existing.envelope_hash != envelope_hash {
                // Payload-digest mismatch under an existing event id —
                // §7.1: a security/error case, never an overwrite.
                return Err(JobsError::idempotency_conflict("inbox_digest_mismatch"));
            }
            Ok(RecordOutcome::Duplicate(existing))
        }
    }
}

/// Record one inbound event that its connector consumed synchronously:
/// the row lands already terminal (`PROCESSED` or `REJECTED`) with its
/// receipt, so the inbox dispatcher never claims it. Dedupe is the same as
/// [`record`]: a replay under an existing id with the same envelope answers
/// `Duplicate` with the stored row, a different envelope is an
/// `IDEMPOTENCY_CONFLICT`. Email-in uses this: the connector runs the
/// commands itself (as the worker principal) and then settles the message
/// here, in the caller's transaction.
pub async fn record_settled(
    tx: &DatabaseTransaction,
    new: &NewInboxMessage,
    state: InboxState,
    receipt: serde_json::Value,
) -> Result<RecordOutcome, JobsError> {
    if !matches!(state, InboxState::Processed | InboxState::Rejected) {
        return Err(JobsError::forbidden("settled_state"));
    }
    check_token(&new.connector_id, "connector_id", MAX_NAME_LEN)?;
    check_token(&new.external_event_id, "external_event_id", MAX_KEY_LEN)?;
    if crate::finance::commands::digest::canonical_json(&new.payload).len() > MAX_JSON_BYTES {
        return Err(JobsError::forbidden("payload_size_bound"));
    }
    if receipt.to_string().len() > MAX_JSON_BYTES {
        return Err(JobsError::forbidden("receipt_bound"));
    }
    let message_id = digest::inbox_message_id(&new.connector_id, &new.external_event_id);
    let envelope_hash = digest::payload_digest(&new.payload);
    let inserted = tx
        .query_one(rowutil::stmt(
            "INSERT INTO inbox_messages \
             (message_id, connector_id, external_event_id, envelope_hash, payload, \
              payload_ref, handler, entity_id, correlation_id, max_attempts, \
              state, receipt, processed_at) \
             VALUES ($1::uuid, $2, $3, $4, $5::jsonb, $6, NULL, $7::uuid, $8, $9, \
                     $10::inbox_state, $11::jsonb, NOW()) \
             ON CONFLICT (connector_id, external_event_id) DO NOTHING \
             RETURNING message_id::text AS message_id",
            vec![
                message_id.to_string().into(),
                new.connector_id.clone().into(),
                new.external_event_id.clone().into(),
                envelope_hash.clone().into(),
                new.payload.to_string().into(),
                new.payload_ref.clone().into(),
                new.entity_id.map(|u| u.to_string()).into(),
                new.correlation_id.clone().into(),
                new.max_attempts.clamp(1, MAX_ATTEMPTS_CAP).into(),
                state.as_str().into(),
                receipt.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    let row = get(tx, &new.connector_id, &new.external_event_id)
        .await?
        .ok_or_else(|| JobsError::dependency("inbox_row_vanished"))?;
    match inserted {
        Some(_) => Ok(RecordOutcome::Recorded(row)),
        None if row.envelope_hash != envelope_hash => {
            Err(JobsError::idempotency_conflict("inbox_digest_mismatch"))
        }
        None => Ok(RecordOutcome::Duplicate(row)),
    }
}

/// Claim up to `spec.limit` received messages under lease. Eligible:
/// `RECEIVED` with `due_at <= now`, or `PROCESSING` with an expired lease
/// (reclaim — fencing advances). Commit the lease before processing.
pub async fn claim(tx: &DatabaseTransaction, spec: &ClaimSpec) -> Result<Vec<InboxRow>, JobsError> {
    check_claim(spec)?;
    let rows = tx
        .query_all(rowutil::stmt(
            "WITH c AS (\
               SELECT message_id FROM inbox_messages \
               WHERE (state = 'RECEIVED' AND due_at <= NOW()) \
                  OR (state = 'PROCESSING' AND lease_expiry <= NOW()) \
               ORDER BY due_at, message_id \
               FOR UPDATE SKIP LOCKED LIMIT $1) \
             UPDATE inbox_messages m SET \
               state = 'PROCESSING', lease_owner = $2, \
               lease_expiry = NOW() + ($3 || 'ms')::interval, \
               fencing = m.fencing + 1, updated_at = NOW() \
             FROM c WHERE m.message_id = c.message_id \
             RETURNING m.message_id::text AS message_id",
            vec![
                spec.limit.into(),
                spec.worker.clone().into(),
                spec.lease_ms.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id = req_uuid(opt_str(row, "message_id")?, "message_id")?;
        out.push(
            get_by_id(tx, id)
                .await?
                .ok_or_else(|| JobsError::dependency("claimed_inbox_vanished"))?,
        );
    }
    Ok(out)
}

/// The claimed message was processed — record the receipt, fenced.
pub async fn complete(
    tx: &DatabaseTransaction,
    message_id: Uuid,
    lease: &Lease,
    receipt: serde_json::Value,
) -> Result<FinalizeKind, JobsError> {
    if receipt.to_string().len() > MAX_JSON_BYTES {
        return Err(JobsError::forbidden("receipt_bound"));
    }
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE inbox_messages SET \
               state = 'PROCESSED', receipt = $4::jsonb, processed_at = NOW(), \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE message_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state = 'PROCESSING'",
            vec![
                message_id.to_string().into(),
                lease.owner.clone().into(),
                lease.fencing.into(),
                receipt.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 0 {
        return Err(JobsError::lease_lost("inbox_messages", message_id));
    }
    Ok(FinalizeKind::Succeeded)
}

/// A recorded failed attempt. Retryable → RECEIVED with backoff; permanent
/// or attempts-exhausted → DEAD + `dead_letters` entry + the
/// `substrate.dead_lettered` outbox event — same fenced tx.
pub async fn fail(
    tx: &DatabaseTransaction,
    message_id: Uuid,
    lease: &Lease,
    failure: &Failure,
) -> Result<FinalizeKind, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT attempts, max_attempts, entity_id::text AS entity_id \
             FROM inbox_messages WHERE message_id = $1::uuid",
            vec![message_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::not_found("inbox_messages", message_id))?;
    let attempts: i32 = row.try_get("", "attempts")?;
    let max_attempts: i32 = row.try_get("", "max_attempts")?;
    let entity_id = opt_uuid(opt_str(&row, "entity_id")?, "entity_id")?;
    let next_attempts = attempts + 1;
    let dead = failure.class == FailureClass::Permanent || next_attempts >= max_attempts;

    let (sql, kind) = if dead {
        (
            "UPDATE inbox_messages SET \
               state = 'DEAD', attempts = $4, last_error_code = $5, \
               last_error_reason = $6, lease_owner = NULL, lease_expiry = NULL, \
               processed_at = NOW(), updated_at = NOW() \
             WHERE message_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state = 'PROCESSING'",
            FinalizeKind::DeadLettered,
        )
    } else {
        (
            "UPDATE inbox_messages SET \
               state = 'RECEIVED', attempts = $4, due_at = NOW() + ($5 || 'ms')::interval, \
               last_error_code = $6, last_error_reason = $7, \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE message_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state = 'PROCESSING'",
            FinalizeKind::RetryScheduled,
        )
    };

    let mut params = vec![
        message_id.to_string().into(),
        lease.owner.clone().into(),
        lease.fencing.into(),
        next_attempts.into(),
    ];
    if dead {
        params.push(failure.code.clone().into());
        params.push(rowutil::truncate(&failure.reason, 512).into());
    } else {
        params.push(backoff_ms(message_id, next_attempts).to_string().into());
        params.push(failure.code.clone().into());
        params.push(rowutil::truncate(&failure.reason, 512).into());
    }

    let res = tx
        .execute(rowutil::stmt(sql, params))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 0 {
        return Err(JobsError::lease_lost("inbox_messages", message_id));
    }

    if dead {
        let reason = if failure.class == FailureClass::Permanent {
            "poison"
        } else {
            "attempts_exhausted"
        };
        super::outbox::dead_letter_in_tx(
            tx,
            DeadLetterSource::Inbox,
            message_id,
            reason,
            failure,
            entity_id,
            &[],
        )
        .await?;
    }
    Ok(kind)
}

/// Read by the dedupe pair — replay lookups resolve by stable identity.
pub async fn get(
    tx: &DatabaseTransaction,
    connector_id: &str,
    external_event_id: &str,
) -> Result<Option<InboxRow>, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!(
                "SELECT {COLUMNS} FROM inbox_messages \
                     WHERE connector_id = $1 AND external_event_id = $2"
            ),
            vec![
                connector_id.to_string().into(),
                external_event_id.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    row.map(|r| decode(&r)).transpose()
}

async fn get_by_id(
    tx: &DatabaseTransaction,
    message_id: Uuid,
) -> Result<Option<InboxRow>, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!("SELECT {COLUMNS} FROM inbox_messages WHERE message_id = $1::uuid"),
            vec![message_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?;
    row.map(|r| decode(&r)).transpose()
}

const COLUMNS: &str = "message_id::text AS message_id, connector_id, external_event_id, \
 received_at, envelope_hash, payload::text AS payload, payload_ref, \
 state::text AS state, handler, entity_id::text AS entity_id, due_at, \
 lease_owner, lease_expiry, fencing, attempts, max_attempts, \
 last_error_code, last_error_reason, receipt::text AS receipt, \
 processed_at, correlation_id";

fn decode(row: &sea_orm::QueryResult) -> Result<InboxRow, JobsError> {
    let state_raw = opt_str(row, "state")?.unwrap_or_default();
    Ok(InboxRow {
        message_id: req_uuid(opt_str(row, "message_id")?, "message_id")?,
        connector_id: req_str(row, "connector_id")?,
        external_event_id: req_str(row, "external_event_id")?,
        received_at: ts(row, "received_at"),
        envelope_hash: req_str(row, "envelope_hash")?,
        payload: opt_json(opt_str(row, "payload")?),
        payload_ref: opt_str(row, "payload_ref")?,
        state: InboxState::parse(&state_raw)
            .ok_or_else(|| JobsError::dependency("inbox_state_decode"))?,
        handler: opt_str(row, "handler")?,
        entity_id: opt_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        due_at: ts(row, "due_at"),
        lease_owner: opt_str(row, "lease_owner")?,
        lease_expiry: ts(row, "lease_expiry"),
        fencing: row.try_get("", "fencing")?,
        attempts: row.try_get("", "attempts")?,
        max_attempts: row.try_get("", "max_attempts")?,
        last_error_code: opt_str(row, "last_error_code")?,
        last_error_reason: opt_str(row, "last_error_reason")?,
        receipt: opt_json(opt_str(row, "receipt")?),
        processed_at: ts(row, "processed_at"),
        correlation_id: opt_str(row, "correlation_id")?,
    })
}
