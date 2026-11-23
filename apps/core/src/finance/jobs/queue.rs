//! Leased jobs (handoff §7.1/§7.2): a typed, versioned, allowlist-dispatched
//! work queue. `enqueue` writes inside the caller's transaction (the command
//! UoW) so the intent commits atomically with the outcome that produced it.
//! `claim` leases rows `FOR UPDATE SKIP LOCKED` inside a short transaction —
//! commit the lease before work, then finalize under `(lease_owner,
//! fencing)` so an expired worker can never overwrite a new owner's result.
//!
//! The dedupe key is the durable at-least-once knob: a re-enqueue under an
//! existing key returns the existing row — recovery never spawns a twin.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::JobsError;
use super::outbox::{backoff_ms, check_claim, check_token};
use super::rowutil::{self, opt_json, opt_str, opt_uuid, req_str, req_uuid, ts};
use super::types::{
    ClaimSpec, DeadLetterSource, EnqueueOutcome, Failure, FailureClass, FinalizeKind, JobRow,
    JobState, Lease, MAX_ATTEMPTS_CAP, MAX_JSON_BYTES, MAX_KEY_LEN, MAX_NAME_LEN,
};

/// The handler of a triggered agent run. Its jobs are claimed only by the
/// conversation worker lane ([`claim_for_entity_handler`]), which bounds itself
/// with its own concurrency limits, so every tenant-wide live-lease budget
/// leaves these rows out: a run that is thinking for minutes must not starve
/// extraction, banking or migration claims.
pub const AGENT_RUN_HANDLER: &str = "agent.run";

/// One job to enqueue inside the caller's transaction.
#[derive(Debug, Clone)]
pub struct NewJob {
    /// Allowlisted handler name (a registry entry — never SQL/shell/model
    /// code in the payload; §7.2).
    pub handler: String,
    pub handler_version: i32,
    /// Stable dedupe identity — re-enqueue under it returns the existing
    /// row. Convention: `"<command_id>:<effect_key>"` or a domain key.
    pub dedupe_key: String,
    /// Typed input — bounded JSON; a *reference*, not code.
    pub input: serde_json::Value,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    /// Originating command receipt / command effect, when produced by one.
    pub command_id: Option<Uuid>,
    pub effect_id: Option<Uuid>,
    /// Earliest claim time (default: now) — scheduling + retry backoff
    /// share this field.
    pub due_at: Option<chrono::DateTime<chrono::Utc>>,
    pub max_attempts: i32,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
}

/// Enqueue inside `tx`. The `dedupe_key` UNIQUE is the linearization
/// point: a re-enqueue under the same key answers with the existing row
/// (`deduplicated: true`) — but only when the staged bytes match;
/// different input under the same key is `IDEMPOTENCY_CONFLICT`.
pub async fn enqueue(
    tx: &DatabaseTransaction,
    tenant_id: &Uuid,
    new: &NewJob,
) -> Result<EnqueueOutcome, JobsError> {
    check_token(&new.handler, "handler", MAX_NAME_LEN)?;
    check_token(&new.dedupe_key, "dedupe_key", MAX_KEY_LEN)?;
    if new.handler_version < 1 {
        return Err(JobsError::forbidden("handler_version_invalid"));
    }
    if crate::finance::commands::digest::canonical_json(&new.input).len() > MAX_JSON_BYTES {
        return Err(JobsError::forbidden("input_size_bound"));
    }
    for c in [&new.correlation_id, &new.causation_id]
        .into_iter()
        .flatten()
    {
        if c.len() > super::types::MAX_CORRELATION_LEN {
            return Err(JobsError::forbidden("correlation_bounds"));
        }
    }
    let job_id = digest::job_identity(tenant_id, &new.dedupe_key);
    let input_digest = digest::payload_digest(&new.input);
    let inserted = tx
        .query_one(rowutil::stmt(
            "INSERT INTO jobs \
             (job_id, dedupe_key, handler, handler_version, input, input_digest, \
              entity_id, book_id, command_id, effect_id, correlation_id, \
              causation_id, due_at, max_attempts) \
             VALUES ($1::uuid, $2, $3, $4, $5::jsonb, $6, $7::uuid, $8::uuid, \
              $9::uuid, $10::uuid, $11, $12, COALESCE($13::timestamptz, NOW()), $14) \
             ON CONFLICT (dedupe_key) DO NOTHING \
             RETURNING job_id::text AS job_id",
            vec![
                job_id.to_string().into(),
                new.dedupe_key.clone().into(),
                new.handler.clone().into(),
                new.handler_version.into(),
                new.input.to_string().into(),
                input_digest.clone().into(),
                new.entity_id.to_string().into(),
                new.book_id.map(|u| u.to_string()).into(),
                new.command_id.map(|u| u.to_string()).into(),
                new.effect_id.map(|u| u.to_string()).into(),
                new.correlation_id.clone().into(),
                new.causation_id.clone().into(),
                new.due_at.map(|t| t.to_rfc3339()).into(),
                new.max_attempts.clamp(1, MAX_ATTEMPTS_CAP).into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    match inserted {
        Some(row) => Ok(EnqueueOutcome {
            job_id: req_uuid(opt_str(&row, "job_id")?, "job_id")?,
            deduplicated: false,
        }),
        None => {
            let existing = tx
                .query_one(rowutil::stmt(
                    "SELECT job_id::text AS job_id, input_digest FROM jobs \
                     WHERE dedupe_key = $1",
                    vec![new.dedupe_key.clone().into()],
                ))
                .await
                .map_err(JobsError::storage)?
                .ok_or_else(|| JobsError::dependency("job_vanished"))?;
            let stored: String = existing.try_get("", "input_digest")?;
            if stored != input_digest {
                return Err(JobsError::idempotency_conflict("job_input_digest_mismatch"));
            }
            Ok(EnqueueOutcome {
                job_id: req_uuid(opt_str(&existing, "job_id")?, "job_id")?,
                deduplicated: true,
            })
        }
    }
}

/// Claim up to `spec.limit` jobs under lease, inside the caller's short
/// transaction — the caller commits before work (§7.2).
///
/// Eligible: `QUEUED` with `due_at <= now` and no cancellation request, or
/// `LEASED` with an expired lease (reclaim — the fencing bump blocks the
/// dead owner's writes). `spec.max_inflight` caps total live leases on
/// this queue — the per-tenant fairness bound.
pub async fn claim(tx: &DatabaseTransaction, spec: &ClaimSpec) -> Result<Vec<JobRow>, JobsError> {
    check_claim(spec)?;
    let live = live_leases(tx).await?;
    let budget = (spec.max_inflight - live).clamp(0, spec.limit);
    if budget == 0 {
        return Ok(vec![]);
    }
    let rows = tx
        .query_all(rowutil::stmt(
            "WITH c AS (\
               SELECT job_id FROM jobs \
               WHERE handler <> $4 \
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
                AGENT_RUN_HANDLER.into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id = req_uuid(opt_str(row, "job_id")?, "job_id")?;
        out.push(
            get(tx, id)
                .await?
                .ok_or_else(|| JobsError::dependency("claimed_job_vanished"))?,
        );
    }
    Ok(out)
}

/// Claim eligible jobs restricted to `handlers` — the supervised host's
/// dispatch allowlist (HC05). Same lease/fencing/inflight discipline as
/// [`claim`]; the handler-name restriction keeps the host from ever
/// stealing rows owned by self-driving lanes (e.g. `banking.import.process`
/// claims its own names). An empty allowlist claims nothing — never run an
/// unfiltered claim when the fleet has no registered handlers.
pub async fn claim_for_handlers(
    tx: &DatabaseTransaction,
    spec: &ClaimSpec,
    handlers: &[String],
) -> Result<Vec<JobRow>, JobsError> {
    check_claim(spec)?;
    if handlers.is_empty() {
        return Ok(vec![]);
    }
    let live = live_leases(tx).await?;
    let budget = (spec.max_inflight - live).clamp(0, spec.limit);
    if budget == 0 {
        return Ok(vec![]);
    }
    let rows = tx
        .query_all(rowutil::stmt(
            "WITH c AS (\
               SELECT job_id FROM jobs \
               WHERE handler = ANY($4::text[]) \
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
                handlers.to_vec().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id = req_uuid(opt_str(row, "job_id")?, "job_id")?;
        out.push(
            get(tx, id)
                .await?
                .ok_or_else(|| JobsError::dependency("claimed_job_vanished"))?,
        );
    }
    Ok(out)
}

/// Claim up to `spec.limit` jobs of one `handler` for one entity, for a lane
/// that owns that handler and bounds its own concurrency. Same lease, fencing
/// and `SKIP LOCKED` discipline as [`claim`], restricted by handler and entity,
/// and without the tenant-wide live-lease budget (`spec.max_inflight` is not
/// consulted): the lane's own limits bound it instead.
pub async fn claim_for_entity_handler(
    tx: &DatabaseTransaction,
    spec: &ClaimSpec,
    handler: &str,
    entity_id: Uuid,
) -> Result<Vec<JobRow>, JobsError> {
    check_claim(spec)?;
    let rows = tx
        .query_all(rowutil::stmt(
            "WITH c AS (\
               SELECT job_id FROM jobs \
               WHERE handler = $4 AND entity_id = $5::uuid \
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
                spec.limit.into(),
                spec.worker.clone().into(),
                spec.lease_ms.to_string().into(),
                handler.to_string().into(),
                entity_id.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id = req_uuid(opt_str(row, "job_id")?, "job_id")?;
        out.push(
            get(tx, id)
                .await?
                .ok_or_else(|| JobsError::dependency("claimed_job_vanished"))?,
        );
    }
    Ok(out)
}

async fn live_leases(tx: &DatabaseTransaction) -> Result<i64, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM jobs \
             WHERE state = 'LEASED' AND lease_expiry > NOW() AND handler <> $1",
            vec![AGENT_RUN_HANDLER.into()],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::dependency("inflight_count"))?;
    let n: String = row.try_get("", "n")?;
    n.parse()
        .map_err(|_| JobsError::dependency("inflight_count_decode"))
}

const COLUMNS: &str = "job_id::text AS job_id, dedupe_key, handler, handler_version, \
 input::text AS input, input_digest, entity_id::text AS entity_id, \
 book_id::text AS book_id, command_id::text AS command_id, \
 effect_id::text AS effect_id, correlation_id, causation_id, due_at, \
 state::text AS state, attempts, max_attempts, lease_owner, lease_expiry, \
 fencing, cancel_requested, last_error_code, last_error_reason, \
 result::text AS result, completed_at";

/// Read one job row.
pub async fn get(tx: &DatabaseTransaction, job_id: Uuid) -> Result<Option<JobRow>, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!("SELECT {COLUMNS} FROM jobs WHERE job_id = $1::uuid"),
            vec![job_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?;
    row.map(|r| decode(&r)).transpose()
}

/// Extend the lease — the worker is still alive and holds the row. Fenced:
/// a reclaimed row rejects the heartbeat (`lease_lost`).
pub async fn heartbeat(
    tx: &DatabaseTransaction,
    job_id: Uuid,
    lease: &Lease,
) -> Result<(), JobsError> {
    let result = tx
        .execute(rowutil::stmt(
            "UPDATE jobs SET lease_expiry = NOW() + ($4 || 'ms')::interval, \
               updated_at = NOW() \
             WHERE job_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state = 'LEASED'",
            vec![
                job_id.to_string().into(),
                lease.owner.clone().into(),
                lease.fencing.into(),
                lease.lease_ms.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    if result.rows_affected() == 0 {
        return Err(JobsError::lease_lost("jobs", job_id));
    }
    Ok(())
}

/// Terminal success — fenced write inside `tx` (the handler's transaction,
/// so the job result commits atomically with the handler's own writes).
pub async fn complete(
    tx: &DatabaseTransaction,
    job_id: Uuid,
    lease: &Lease,
    result: serde_json::Value,
) -> Result<FinalizeKind, JobsError> {
    if result.to_string().len() > MAX_JSON_BYTES {
        return Err(JobsError::forbidden("result_bound"));
    }
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE jobs SET \
               state = 'SUCCEEDED', result = $4::jsonb, completed_at = NOW(), \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE job_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state = 'LEASED'",
            vec![
                job_id.to_string().into(),
                lease.owner.clone().into(),
                lease.fencing.into(),
                result.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 0 {
        return Err(JobsError::lease_lost("jobs", job_id));
    }
    Ok(FinalizeKind::Succeeded)
}

/// A recorded failed attempt. Retryable → QUEUED with `due_at` backoff;
/// permanent or attempts-exhausted → DEAD + `dead_letters` entry +
/// `substrate.dead_lettered` outbox event — same fenced tx.
pub async fn fail(
    tx: &DatabaseTransaction,
    job_id: Uuid,
    lease: &Lease,
    failure: &Failure,
) -> Result<FinalizeKind, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT attempts, max_attempts, entity_id::text AS entity_id \
             FROM jobs WHERE job_id = $1::uuid",
            vec![job_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::not_found("jobs", job_id))?;
    let attempts: i32 = row.try_get("", "attempts")?;
    let max_attempts: i32 = row.try_get("", "max_attempts")?;
    let entity_id = req_uuid(opt_str(&row, "entity_id")?, "entity_id")?;
    let next_attempts = attempts + 1;
    let dead = failure.class == FailureClass::Permanent || next_attempts >= max_attempts;

    let (sql, kind) = if dead {
        (
            "UPDATE jobs SET \
               state = 'DEAD', attempts = $4, last_error_code = $5, \
               last_error_reason = $6, lease_owner = NULL, lease_expiry = NULL, \
               completed_at = NOW(), updated_at = NOW() \
             WHERE job_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state = 'LEASED'",
            FinalizeKind::DeadLettered,
        )
    } else {
        (
            "UPDATE jobs SET \
               state = 'QUEUED', attempts = $4, due_at = NOW() + ($5 || 'ms')::interval, \
               last_error_code = $6, last_error_reason = $7, \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE job_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state = 'LEASED'",
            FinalizeKind::RetryScheduled,
        )
    };

    let mut params = vec![
        job_id.to_string().into(),
        lease.owner.clone().into(),
        lease.fencing.into(),
        next_attempts.into(),
    ];
    if dead {
        params.push(failure.code.clone().into());
        params.push(rowutil::truncate(&failure.reason, 512).into());
    } else {
        params.push(backoff_ms(job_id, next_attempts).to_string().into());
        params.push(failure.code.clone().into());
        params.push(rowutil::truncate(&failure.reason, 512).into());
    }

    let res = tx
        .execute(rowutil::stmt(sql, params))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 0 {
        return Err(JobsError::lease_lost("jobs", job_id));
    }

    if dead {
        let reason = if failure.class == FailureClass::Permanent {
            "permanent_failure"
        } else {
            "attempts_exhausted"
        };
        super::outbox::dead_letter_in_tx(
            tx,
            DeadLetterSource::Job,
            job_id,
            reason,
            failure,
            Some(entity_id),
            &[],
        )
        .await?;
    }
    Ok(kind)
}

/// Cancellation request (§7.2): pre-claim cancels the dispatch outright;
/// post-claim sets the flag — the worker's eventual result is the
/// authoritative recorded outcome, not the request.
pub async fn request_cancel(tx: &DatabaseTransaction, job_id: Uuid) -> Result<JobState, JobsError> {
    // Pre-claim: QUEUED → CANCELLED.
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE jobs SET state = 'CANCELLED', cancel_requested = TRUE, \
               completed_at = NOW(), updated_at = NOW() \
             WHERE job_id = $1::uuid AND state = 'QUEUED'",
            vec![job_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 1 {
        return Ok(JobState::Cancelled);
    }
    // Post-claim: flag only — the lease holder's finalize writes the truth.
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE jobs SET cancel_requested = TRUE, updated_at = NOW() \
             WHERE job_id = $1::uuid AND state = 'LEASED'",
            vec![job_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 1 {
        return Ok(JobState::Leased);
    }
    let existing = get(tx, job_id)
        .await?
        .ok_or_else(|| JobsError::not_found("jobs", job_id))?;
    Ok(existing.state)
}

fn decode(row: &sea_orm::QueryResult) -> Result<JobRow, JobsError> {
    let state_raw = opt_str(row, "state")?.unwrap_or_default();
    Ok(JobRow {
        job_id: req_uuid(opt_str(row, "job_id")?, "job_id")?,
        dedupe_key: req_str(row, "dedupe_key")?,
        handler: req_str(row, "handler")?,
        handler_version: row.try_get("", "handler_version")?,
        input: opt_json(opt_str(row, "input")?).unwrap_or(serde_json::Value::Null),
        input_digest: req_str(row, "input_digest")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        book_id: opt_uuid(opt_str(row, "book_id")?, "book_id")?,
        command_id: opt_uuid(opt_str(row, "command_id")?, "command_id")?,
        effect_id: opt_uuid(opt_str(row, "effect_id")?, "effect_id")?,
        correlation_id: opt_str(row, "correlation_id")?,
        causation_id: opt_str(row, "causation_id")?,
        due_at: ts(row, "due_at"),
        state: JobState::parse(&state_raw)
            .ok_or_else(|| JobsError::dependency("job_state_decode"))?,
        attempts: row.try_get("", "attempts")?,
        max_attempts: row.try_get("", "max_attempts")?,
        lease_owner: opt_str(row, "lease_owner")?,
        lease_expiry: ts(row, "lease_expiry"),
        fencing: row.try_get("", "fencing")?,
        cancel_requested: row.try_get("", "cancel_requested")?,
        last_error_code: opt_str(row, "last_error_code")?,
        last_error_reason: opt_str(row, "last_error_reason")?,
        result: opt_json(opt_str(row, "result")?),
        completed_at: ts(row, "completed_at"),
    })
}
