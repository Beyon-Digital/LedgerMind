//! Transactional outbox (handoff §7.1): `stage` writes the immutable event
//! row plus its delivery rows INSIDE the caller's business transaction —
//! the command UoW — so the transport intent commits or rolls back
//! atomically with the outcome it describes. Workers drain the separate
//! mutable `outbox_deliveries` rows under lease + fencing.
//!
//! `command_effects` (P06) is the effect *ledger*; this is the transport:
//! an event staged here is delivered at least once, and the consumer side
//! dedupes durably (`inbox`).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::dead;
use super::digest;
use super::error::JobsError;
use super::rowutil::{self, opt_json, opt_str, opt_uuid, req_str, req_uuid, ts};
use super::types::{
    ClaimSpec, DeadLetterSource, DeliveryRow, DeliveryState, Failure, FailureClass, FinalizeKind,
    Lease, OutboxEventRow, MAX_JSON_BYTES, MAX_KEY_LEN, MAX_NAME_LEN, RETRY_BACKOFF_BASE_MS,
    RETRY_BACKOFF_CAP_MS,
};

/// One event to stage inside the business transaction.
#[derive(Debug, Clone)]
pub struct NewOutboxEvent {
    /// Caller-stable key — `event_id` derives from `(entity_id,
    /// event_key)`; a replay of the stage call restages the same identity
    /// and dedupes on matching `payload_digest`.
    pub event_key: String,
    pub event_type: String,
    pub contract_version: i32,
    /// Originating command receipt / effect, when produced by one.
    pub command_id: Option<Uuid>,
    pub effect_id: Option<Uuid>,
    pub entity_id: Uuid,
    pub aggregate_kind: Option<String>,
    pub aggregate_id: Option<Uuid>,
    pub aggregate_version: Option<i64>,
    pub payload: serde_json::Value,
    /// Safe reference (document/blob handle) when the payload lives
    /// elsewhere — never a credential.
    pub payload_ref: Option<String>,
    /// When the event becomes deliverable (default: now).
    pub available_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Delivery channels to seed (default `["default"]`). One delivery row
    /// per channel — each is drained and finalized independently.
    pub channels: Vec<String>,
    pub max_attempts: i32,
}

/// Stage one outbox event inside `tx`. Returns the deterministic
/// `event_id`. Re-staging the same `(entity, key)` with identical payload
/// dedupes; different bytes under the same key is
/// `IDEMPOTENCY_CONFLICT` — never an overwrite.
pub async fn stage(tx: &DatabaseTransaction, new: &NewOutboxEvent) -> Result<Uuid, JobsError> {
    check_token(&new.event_key, "event_key", MAX_KEY_LEN)?;
    check_token(&new.event_type, "event_type", MAX_NAME_LEN)?;
    if new.contract_version < 1 {
        return Err(JobsError::forbidden("contract_version_invalid"));
    }
    let payload_digest = digest::payload_digest(&new.payload);
    if crate::finance::commands::digest::canonical_json(&new.payload).len() > MAX_JSON_BYTES {
        return Err(JobsError::forbidden("payload_size_bound"));
    }
    if new
        .channels
        .iter()
        .any(|c| c.is_empty() || c.len() > MAX_NAME_LEN)
    {
        return Err(JobsError::forbidden("channel_bounds"));
    }
    if let Some(r) = &new.payload_ref {
        if r.is_empty() || r.len() > 256 {
            return Err(JobsError::forbidden("payload_ref_bounds"));
        }
    }

    let event_id = digest::outbox_event_id(&new.entity_id, &new.event_key);

    // Insert the immutable event row; dedupe on the stable identity.
    let inserted = tx
        .query_one(rowutil::stmt(
            "INSERT INTO outbox_events \
             (event_id, event_key, event_type, contract_version, command_id, \
              effect_id, entity_id, aggregate_kind, aggregate_id, \
              aggregate_version, payload, payload_ref, payload_digest, available_at) \
             VALUES ($1::uuid, $2, $3, $4, $5::uuid, $6::uuid, $7::uuid, $8, $9::uuid, \
              $10, $11::jsonb, $12, $13, COALESCE($14::timestamptz, NOW())) \
             ON CONFLICT (event_id) DO NOTHING \
             RETURNING event_id",
            vec![
                event_id.to_string().into(),
                new.event_key.clone().into(),
                new.event_type.clone().into(),
                new.contract_version.into(),
                new.command_id.map(|u| u.to_string()).into(),
                new.effect_id.map(|u| u.to_string()).into(),
                new.entity_id.to_string().into(),
                new.aggregate_kind.clone().into(),
                new.aggregate_id.map(|u| u.to_string()).into(),
                new.aggregate_version.into(),
                new.payload.to_string().into(),
                new.payload_ref.clone().into(),
                payload_digest.clone().into(),
                new.available_at.map(|t| t.to_rfc3339()).into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;

    match inserted {
        Some(_) => {
            // Fresh event — seed one delivery row per channel.
            let channels: Vec<String> = if new.channels.is_empty() {
                vec!["default".to_string()]
            } else {
                new.channels.clone()
            };
            for channel in channels {
                let delivery_id = digest::delivery_id(&event_id, &channel);
                tx.execute(rowutil::stmt(
                    "INSERT INTO outbox_deliveries \
                     (delivery_id, event_id, channel, max_attempts) \
                     VALUES ($1::uuid, $2::uuid, $3, $4) \
                     ON CONFLICT (event_id, channel) DO NOTHING",
                    vec![
                        delivery_id.to_string().into(),
                        event_id.to_string().into(),
                        channel.into(),
                        new.max_attempts.clamp(1, 32).into(),
                    ],
                ))
                .await
                .map_err(JobsError::storage)?;
            }
        }
        None => {
            // Existing event under this identity — the staged bytes must
            // match exactly; otherwise this is a different event trying to
            // reuse a key (security/error case, §7.1).
            let existing = tx
                .query_one(rowutil::stmt(
                    "SELECT payload_digest FROM outbox_events WHERE event_id = $1::uuid",
                    vec![event_id.to_string().into()],
                ))
                .await
                .map_err(JobsError::storage)?
                .ok_or_else(|| JobsError::dependency("outbox_event_vanished"))?;
            let stored: String = existing.try_get("", "payload_digest")?;
            if stored != payload_digest {
                return Err(JobsError::idempotency_conflict(
                    "outbox_payload_digest_mismatch",
                ));
            }
        }
    }
    Ok(event_id)
}

/// Claim up to `spec.limit` deliveries on `channel` under lease.
///
/// Eligibility: `PENDING` with `due_at <= now` whose parent event is
/// `available_at <= now`, or `CLAIMED` with an expired lease. Rows lock
/// `FOR UPDATE … SKIP LOCKED` inside the caller's (short) tx, the lease is
/// stamped, and `fencing` advances — the caller commits before any
/// external work (§7.2). Returns the leased rows.
pub async fn claim(
    tx: &DatabaseTransaction,
    channel: &str,
    spec: &ClaimSpec,
) -> Result<Vec<DeliveryRow>, JobsError> {
    check_claim(spec)?;
    check_token(channel, "channel", MAX_NAME_LEN)?;
    // Per-queue in-flight bound (per-tenant fairness): total live leases
    // across all workers stays under spec.max_inflight.
    let live = live_leases(tx).await?;
    let budget = (spec.max_inflight - live).clamp(0, spec.limit);
    if budget == 0 {
        return Ok(vec![]);
    }
    let rows = tx
        .query_all(rowutil::stmt(
            "WITH c AS (\
               SELECT d.delivery_id FROM outbox_deliveries d \
               JOIN outbox_events e ON e.event_id = d.event_id \
               WHERE d.channel = $1 AND (\
                 (d.state = 'PENDING' AND d.due_at <= NOW() AND e.available_at <= NOW()) \
                 OR (d.state = 'CLAIMED' AND d.lease_expiry <= NOW())) \
               ORDER BY d.due_at, d.delivery_id \
               FOR UPDATE OF d SKIP LOCKED LIMIT $2) \
             UPDATE outbox_deliveries d SET \
               state = 'CLAIMED', lease_owner = $3, \
               lease_expiry = NOW() + ($4 || 'ms')::interval, \
               fencing = d.fencing + 1, updated_at = NOW() \
             FROM c WHERE d.delivery_id = c.delivery_id \
             RETURNING d.delivery_id::text AS delivery_id, \
               d.event_id::text AS event_id, d.channel, d.state::text AS state, \
               d.due_at, d.lease_owner, d.lease_expiry, d.fencing, d.attempts, \
               d.max_attempts, d.last_error_code, d.last_error_reason, \
               d.delivered_at, d.delivery_proof::text AS delivery_proof",
            vec![
                channel.to_string().into(),
                budget.into(),
                spec.worker.clone().into(),
                spec.lease_ms.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let event_id = req_uuid(opt_str(row, "event_id")?, "event_id")?;
        let event = load_event(tx, &event_id).await?;
        out.push(decode_delivery(row, event)?);
    }
    Ok(out)
}

async fn live_leases(tx: &DatabaseTransaction) -> Result<i64, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM outbox_deliveries \
             WHERE state = 'CLAIMED' AND lease_expiry > NOW()",
            vec![],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::dependency("inflight_count"))?;
    let n: String = row.try_get("", "n")?;
    n.parse()
        .map_err(|_| JobsError::dependency("inflight_count_decode"))
}

/// The claimed delivery was handed to the adapter successfully — fenced
/// terminal write.
pub async fn mark_delivered(
    tx: &DatabaseTransaction,
    delivery_id: Uuid,
    lease: &Lease,
    proof: Option<serde_json::Value>,
) -> Result<(), JobsError> {
    if let Some(p) = &proof {
        if p.to_string().len() > MAX_JSON_BYTES {
            return Err(JobsError::forbidden("delivery_proof_bound"));
        }
    }
    let result = tx
        .execute(rowutil::stmt(
            "UPDATE outbox_deliveries SET \
               state = 'DELIVERED', delivered_at = NOW(), delivery_proof = $4::jsonb, \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE delivery_id = $1::uuid AND lease_owner = $2 AND fencing = $3",
            vec![
                delivery_id.to_string().into(),
                lease.owner.clone().into(),
                lease.fencing.into(),
                proof.map(|p| p.to_string()).into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    if result.rows_affected() == 0 {
        return Err(JobsError::lease_lost("outbox_deliveries", delivery_id));
    }
    Ok(())
}

/// The adapter reported failure. Retryable → back to PENDING with capped
/// backoff+jitter; permanent or attempts-exhausted → DEAD + a
/// `dead_letters` entry + a `substrate.dead_lettered` outbox event on the
/// `workitems` channel (the P10 WorkItem projection seam), all in the same
/// fenced tx.
pub async fn mark_failed(
    tx: &DatabaseTransaction,
    delivery_id: Uuid,
    lease: &Lease,
    failure: &Failure,
) -> Result<FinalizeKind, JobsError> {
    // Metadata read — the fence is the UPDATE below; this only shapes it.
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT attempts, max_attempts, event_id::text AS event_id \
             FROM outbox_deliveries WHERE delivery_id = $1::uuid",
            vec![delivery_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::not_found("outbox_deliveries", delivery_id))?;
    let attempts: i32 = row.try_get("", "attempts")?;
    let max_attempts: i32 = row.try_get("", "max_attempts")?;
    let event_id = req_uuid(opt_str(&row, "event_id")?, "event_id")?;
    let event = load_event(tx, &event_id).await?;
    let next_attempts = attempts + 1;
    let dead = failure.class == FailureClass::Permanent || next_attempts >= max_attempts;

    let (sql, kind) = if dead {
        (
            "UPDATE outbox_deliveries SET \
               state = 'DEAD', attempts = $4, last_error_code = $5, \
               last_error_reason = $6, lease_owner = NULL, lease_expiry = NULL, \
               updated_at = NOW() \
             WHERE delivery_id = $1::uuid AND lease_owner = $2 AND fencing = $3",
            FinalizeKind::DeadLettered,
        )
    } else {
        (
            "UPDATE outbox_deliveries SET \
               state = 'PENDING', attempts = $4, due_at = NOW() + ($5 || 'ms')::interval, \
               last_error_code = $6, last_error_reason = $7, \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE delivery_id = $1::uuid AND lease_owner = $2 AND fencing = $3",
            FinalizeKind::RetryScheduled,
        )
    };

    let mut params = vec![
        delivery_id.to_string().into(),
        lease.owner.clone().into(),
        lease.fencing.into(),
        next_attempts.into(),
    ];
    if dead {
        params.push(failure.code.clone().into());
        params.push(rowutil::truncate(&failure.reason, 512).into());
    } else {
        params.push(backoff_ms(delivery_id, next_attempts).to_string().into());
        params.push(failure.code.clone().into());
        params.push(rowutil::truncate(&failure.reason, 512).into());
    }

    let result = tx
        .execute(rowutil::stmt(sql, params))
        .await
        .map_err(JobsError::storage)?;
    if result.rows_affected() == 0 {
        return Err(JobsError::lease_lost("outbox_deliveries", delivery_id));
    }

    if dead {
        let reason = if failure.class == FailureClass::Permanent {
            "permanent_failure"
        } else {
            "attempts_exhausted"
        };
        dead_letter_in_tx(
            tx,
            DeadLetterSource::Delivery,
            delivery_id,
            reason,
            failure,
            Some(event.entity_id),
            &[
                ("channel", serde_json::Value::String(event.event_type)),
                ("event_id", serde_json::Value::String(event_id.to_string())),
            ],
        )
        .await?;
    }
    Ok(kind)
}

/// Record a dead-letter + emit `substrate.dead_lettered` on the
/// `workitems` channel — the seam P10's WorkItem projection drains.
/// `extra` key/value pairs are appended to `safe_detail`.
pub(crate) async fn dead_letter_in_tx(
    tx: &DatabaseTransaction,
    source: DeadLetterSource,
    source_id: Uuid,
    reason_code: &str,
    failure: &Failure,
    entity_id: Option<Uuid>,
    extra: &[(&str, serde_json::Value)],
) -> Result<Uuid, JobsError> {
    let mut detail = serde_json::json!({
        "error_code": failure.code,
        "error_reason": rowutil::truncate(&failure.reason, super::types::MAX_REASON_LEN),
    });
    if let serde_json::Value::Object(ref mut map) = detail {
        for (k, v) in extra {
            map.insert((*k).to_string(), v.clone());
        }
    }
    let dl = dead::NewDeadLetter {
        source,
        source_id,
        reason_code: reason_code.to_string(),
        safe_detail: detail.clone(),
        action_hints: vec![
            "retry".to_string(),
            "reconcile".to_string(),
            "dismiss".to_string(),
        ],
        entity_id,
    };
    let dead_letter_id = dead::record(tx, &dl).await?;

    // The WorkItem projection hook — an outbox event on the `workitems`
    // channel carrying only safe identifiers (no payloads/secrets).
    if let Some(entity) = entity_id {
        let event = NewOutboxEvent {
            event_key: format!("dead-letter:{source:?}:{source_id}"),
            event_type: "substrate.dead_lettered".to_string(),
            contract_version: 1,
            command_id: None,
            effect_id: None,
            entity_id: entity,
            aggregate_kind: Some("dead_letters".to_string()),
            aggregate_id: Some(dead_letter_id),
            aggregate_version: None,
            payload: serde_json::json!({
                "dead_letter_id": dead_letter_id.to_string(),
                "source_kind": source.as_str(),
                "source_id": source_id.to_string(),
                "reason_code": reason_code,
            }),
            payload_ref: None,
            available_at: None,
            channels: vec!["workitems".to_string()],
            max_attempts: 8,
        };
        stage(tx, &event).await?;
    }
    Ok(dead_letter_id)
}

async fn load_event(
    tx: &DatabaseTransaction,
    event_id: &Uuid,
) -> Result<OutboxEventRow, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT event_id::text AS event_id, event_key, event_type, contract_version, \
               command_id::text AS command_id, effect_id::text AS effect_id, \
               entity_id::text AS entity_id, aggregate_kind, aggregate_id::text AS aggregate_id, \
               aggregate_version, payload::text AS payload, payload_ref, payload_digest, \
               occurred_at, available_at \
             FROM outbox_events WHERE event_id = $1::uuid",
            vec![event_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::dependency("outbox_event_orphaned"))?;
    decode_event(&row)
}

fn decode_delivery(
    row: &sea_orm::QueryResult,
    event: OutboxEventRow,
) -> Result<DeliveryRow, JobsError> {
    let state_raw: String = row
        .try_get::<Option<String>>("", "state")?
        .unwrap_or_default();
    Ok(DeliveryRow {
        delivery_id: req_uuid(opt_str(row, "delivery_id")?, "delivery_id")?,
        event_id: event.event_id,
        channel: req_str(row, "channel")?,
        state: DeliveryState::parse(&state_raw)
            .ok_or_else(|| JobsError::dependency("delivery_state_decode"))?,
        due_at: ts(row, "due_at"),
        lease_owner: opt_str(row, "lease_owner")?,
        lease_expiry: ts(row, "lease_expiry"),
        fencing: row.try_get("", "fencing")?,
        attempts: row.try_get("", "attempts")?,
        max_attempts: row.try_get("", "max_attempts")?,
        last_error_code: opt_str(row, "last_error_code")?,
        last_error_reason: opt_str(row, "last_error_reason")?,
        delivered_at: ts(row, "delivered_at"),
        delivery_proof: opt_json(opt_str(row, "delivery_proof")?),
        event,
    })
}

fn decode_event(row: &sea_orm::QueryResult) -> Result<OutboxEventRow, JobsError> {
    Ok(OutboxEventRow {
        event_id: req_uuid(opt_str(row, "event_id")?, "event_id")?,
        event_key: req_str(row, "event_key")?,
        event_type: req_str(row, "event_type")?,
        contract_version: row.try_get("", "contract_version")?,
        command_id: opt_uuid(opt_str(row, "command_id")?, "command_id")?,
        effect_id: opt_uuid(opt_str(row, "effect_id")?, "effect_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        aggregate_kind: opt_str(row, "aggregate_kind")?,
        aggregate_id: opt_uuid(opt_str(row, "aggregate_id")?, "aggregate_id")?,
        aggregate_version: row.try_get("", "aggregate_version")?,
        payload: opt_json(opt_str(row, "payload")?).unwrap_or(serde_json::Value::Null),
        payload_ref: opt_str(row, "payload_ref")?,
        payload_digest: req_str(row, "payload_digest")?,
        occurred_at: ts(row, "occurred_at"),
        available_at: ts(row, "available_at"),
    })
}

/// Capped exponential backoff with deterministic per-row jitter.
pub(crate) fn backoff_ms(row_id: Uuid, attempts: i32) -> i64 {
    let shift = (attempts.saturating_sub(1)).clamp(0, 16) as u32;
    let base = RETRY_BACKOFF_BASE_MS
        .saturating_mul(1_i64.checked_shl(shift).unwrap_or(i64::MAX))
        .min(RETRY_BACKOFF_CAP_MS);
    base + digest::backoff_jitter_ms(&row_id, RETRY_BACKOFF_BASE_MS)
}

pub(crate) fn check_claim(spec: &ClaimSpec) -> Result<(), JobsError> {
    if spec.worker.is_empty() || spec.worker.len() > super::types::MAX_OWNER_LEN {
        return Err(JobsError::forbidden("worker_bounds"));
    }
    if !(1..=super::types::MAX_CLAIM_BATCH).contains(&spec.limit) {
        return Err(JobsError::forbidden("claim_limit_bounds"));
    }
    if !(0..=super::types::MAX_LEASE_MS).contains(&spec.lease_ms) {
        return Err(JobsError::forbidden("lease_bounds"));
    }
    if spec.max_inflight < 1 || spec.max_inflight > super::types::MAX_CLAIM_BATCH {
        return Err(JobsError::forbidden("max_inflight_bounds"));
    }
    Ok(())
}

pub(crate) fn check_token(s: &str, what: &'static str, max: usize) -> Result<(), JobsError> {
    if s.is_empty() || s.len() > max {
        return Err(JobsError::forbidden(what));
    }
    Ok(())
}
