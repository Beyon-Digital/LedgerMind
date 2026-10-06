//! External-effect substrate (handoff §7.1/§7.3): outbound effect intents
//! (webhook/notification/provider calls) staged inside the caller's
//! transaction and dispatched by workers under lease + fencing. Identities
//! carry the P06 deterministic discipline: `effect_id` derives from the
//! caller-stable `execution_key`, and `provider_idempotency_key` is sent
//! verbatim on every attempt — recovery never regenerates it.
//!
//! The §7.3 chain: PREPARED → APPROVED → CLAIMED → SUBMITTED →
//! (CONFIRMED | FAILED | OUTCOME_UNKNOWN), plus CANCELLED.
//! `OUTCOME_UNKNOWN` is a parked, non-claimable state: a non-idempotent
//! effect whose outcome cannot be established is NEVER blindly retried —
//! only `reconcile` resolves it, and the park leaves a `dead_letters`
//! entry so the ambiguity surfaces as an actionable record (P10 WorkItem
//! seam). A DB lease alone does not fence a remote provider (§7.2) — the
//! substrate's rule is that ambiguity parks, and re-driving always reuses
//! the same provider idempotency key.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::JobsError;
use super::outbox::{self, backoff_ms, check_claim, check_token};
use super::rowutil::{self, opt_json, opt_str, opt_uuid, req_str, req_uuid, ts};
use super::types::{
    ClaimSpec, DeadLetterSource, EffectState, ExternalEffectRow, Failure, FailureClass,
    FinalizeKind, Lease, MAX_ATTEMPTS_CAP, MAX_JSON_BYTES, MAX_KEY_LEN, MAX_NAME_LEN,
};

/// One outbound effect intent staged inside the caller's transaction.
#[derive(Debug, Clone)]
pub struct NewExternalEffect {
    /// Caller-stable key — `effect_id` derives from `(entity_id,
    /// execution_key)`; re-staging the same key dedupes on matching
    /// digests, and different bytes under the same key conflict.
    pub execution_key: String,
    /// Allowlisted connector + operation (e.g. `"payments.acme"` /
    /// `"submit"`). Versioned.
    pub connector: String,
    pub operation: String,
    pub contract_version: i32,
    pub entity_id: Uuid,
    /// Originating command receipt / `command_effects` row, when produced
    /// by one — the P06 lineage link.
    pub command_id: Option<Uuid>,
    pub command_effect_id: Option<Uuid>,
    /// Immutable destination material + payload — both digested; adapters
    /// never see more than this.
    pub destination: serde_json::Value,
    pub payload: serde_json::Value,
    /// Sent verbatim to the provider on every attempt; never regenerated.
    pub provider_idempotency_key: String,
    /// Adapter-declared: the operation is safely repeatable under the same
    /// provider key (provider dedupes). `false` ops park on ambiguity.
    pub idempotent: bool,
    /// `true` when the staging command already holds the bound approval —
    /// the row lands APPROVED (the approval decision belongs to the
    /// command/approval layer; the substrate records it). `false` lands
    /// PREPARED and needs `approve`.
    pub approved: bool,
    pub approval_ref: Option<String>,
    pub max_attempts: i32,
    pub correlation_id: Option<String>,
}

/// Stage one effect inside `tx`. Returns the deterministic `effect_id`.
/// Re-staging the same `execution_key` with identical digests dedupes
/// (replay of a consumed effect does not re-emit — §7.3); different bytes
/// under the same key is `IDEMPOTENCY_CONFLICT`.
pub async fn stage(tx: &DatabaseTransaction, new: &NewExternalEffect) -> Result<Uuid, JobsError> {
    check_token(&new.execution_key, "execution_key", MAX_KEY_LEN)?;
    check_token(&new.connector, "connector", MAX_NAME_LEN)?;
    check_token(&new.operation, "operation", MAX_NAME_LEN)?;
    check_token(
        &new.provider_idempotency_key,
        "provider_idempotency_key",
        MAX_KEY_LEN,
    )?;
    if new.contract_version < 1 {
        return Err(JobsError::forbidden("contract_version_invalid"));
    }
    let destination_digest = digest::payload_digest(&new.destination);
    let payload_digest = digest::payload_digest(&new.payload);
    for (v, what) in [(&new.destination, "destination"), (&new.payload, "payload")] {
        if crate::finance::commands::digest::canonical_json(v).len() > MAX_JSON_BYTES {
            return Err(JobsError::forbidden(match what {
                "destination" => "destination_size_bound",
                _ => "payload_size_bound",
            }));
        }
    }
    let effect_id = digest::effect_id(&new.entity_id, &new.execution_key);
    let state = if new.approved { "APPROVED" } else { "PREPARED" };
    let inserted = tx
        .query_one(rowutil::stmt(
            "INSERT INTO external_effects \
             (effect_id, execution_key, connector, operation, contract_version, \
              entity_id, command_id, command_effect_id, destination_digest, \
              payload_digest, destination, payload, provider_idempotency_key, \
              state, idempotent, approval_ref, max_attempts) \
             VALUES ($1::uuid, $2, $3, $4, $5, $6::uuid, $7::uuid, $8::uuid, $9, $10, \
              $11::jsonb, $12::jsonb, $13, $14::effect_state, $15, $16, $17) \
             ON CONFLICT (execution_key) DO NOTHING \
             RETURNING effect_id::text AS effect_id",
            vec![
                effect_id.to_string().into(),
                new.execution_key.clone().into(),
                new.connector.clone().into(),
                new.operation.clone().into(),
                new.contract_version.into(),
                new.entity_id.to_string().into(),
                new.command_id.map(|u| u.to_string()).into(),
                new.command_effect_id.map(|u| u.to_string()).into(),
                destination_digest.clone().into(),
                payload_digest.clone().into(),
                new.destination.to_string().into(),
                new.payload.to_string().into(),
                new.provider_idempotency_key.clone().into(),
                state.into(),
                new.idempotent.into(),
                new.approval_ref.clone().into(),
                new.max_attempts.clamp(1, MAX_ATTEMPTS_CAP).into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    match inserted {
        Some(_) => Ok(effect_id),
        None => {
            let existing = tx
                .query_one(rowutil::stmt(
                    "SELECT destination_digest, payload_digest FROM external_effects \
                     WHERE execution_key = $1",
                    vec![new.execution_key.clone().into()],
                ))
                .await
                .map_err(JobsError::storage)?
                .ok_or_else(|| JobsError::dependency("effect_vanished"))?;
            let stored_dest: String = existing.try_get("", "destination_digest")?;
            let stored_payload: String = existing.try_get("", "payload_digest")?;
            if stored_dest != destination_digest || stored_payload != payload_digest {
                return Err(JobsError::idempotency_conflict("effect_digest_mismatch"));
            }
            Ok(effect_id)
        }
    }
}

/// PREPARED → APPROVED — records the approval reference the bound
/// approval layer (P10) produced. Idempotent on APPROVED.
pub async fn approve(
    tx: &DatabaseTransaction,
    effect_id: Uuid,
    approval_ref: &str,
) -> Result<EffectState, JobsError> {
    check_token(approval_ref, "approval_ref", MAX_KEY_LEN)?;
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE external_effects SET state = 'APPROVED', approval_ref = $2, \
               updated_at = NOW() \
             WHERE effect_id = $1::uuid AND state = 'PREPARED'",
            vec![effect_id.to_string().into(), approval_ref.into()],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 1 {
        return Ok(EffectState::Approved);
    }
    let existing = get(tx, effect_id)
        .await?
        .ok_or_else(|| JobsError::not_found("external_effects", effect_id))?;
    Ok(existing.state)
}

/// Claim up to `spec.limit` APPROVED effects under lease — inside the
/// caller's short tx; commit the lease before dispatch (§7.2).
///
/// First, the expiry sweep reclaims `CLAIMED`/`SUBMITTED` rows whose lease
/// expired: *idempotent* rows return to `APPROVED` (re-drive under the same
/// provider key is safe); *non-idempotent* rows are parked
/// (`OUTCOME_UNKNOWN`, `reconciliation='PARKED'` + a dead-letter record) —
/// their outcome cannot be established, so they are never re-driven
/// blindly. In both cases `fencing` advances so the dead owner's writes
/// miss.
pub async fn claim(
    tx: &DatabaseTransaction,
    spec: &ClaimSpec,
) -> Result<Vec<ExternalEffectRow>, JobsError> {
    check_claim(spec)?;
    reclaim_expired(tx).await?;

    let live = live_leases(tx).await?;
    let budget = (spec.max_inflight - live).clamp(0, spec.limit);
    if budget == 0 {
        return Ok(vec![]);
    }
    let rows = tx
        .query_all(rowutil::stmt(
            "WITH c AS (\
               SELECT effect_id FROM external_effects \
               WHERE state = 'APPROVED' AND due_at <= NOW() \
                 AND NOT cancellation_requested \
               ORDER BY due_at, effect_id \
               FOR UPDATE SKIP LOCKED LIMIT $1) \
             UPDATE external_effects e SET \
               state = 'CLAIMED', lease_owner = $2, \
               lease_expiry = NOW() + ($3 || 'ms')::interval, \
               fencing = e.fencing + 1, last_attempt_at = NOW(), \
               last_checked_at = NOW(), updated_at = NOW() \
             FROM c WHERE e.effect_id = c.effect_id \
             RETURNING e.effect_id::text AS effect_id",
            vec![
                budget.into(),
                spec.worker.clone().into(),
                spec.lease_ms.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id = req_uuid(opt_str(row, "effect_id")?, "effect_id")?;
        out.push(
            get(tx, id)
                .await?
                .ok_or_else(|| JobsError::dependency("claimed_effect_vanished"))?,
        );
    }
    Ok(out)
}

/// Claim APPROVED effects restricted to `connectors` — the supervised
/// host's connector allowlist (HC05). Lanes that drive effects inside
/// their own command transactions (e.g. `psp:*` dispatch) stay
/// lane-owned: the host never claims a connector it cannot dispatch, so
/// an unregistered or deliberately disabled provider's rows remain
/// truthfully APPROVED rather than being stolen and force-failed.
/// An empty allowlist claims nothing.
pub async fn claim_for_connectors(
    tx: &DatabaseTransaction,
    spec: &ClaimSpec,
    connectors: &[String],
) -> Result<Vec<ExternalEffectRow>, JobsError> {
    check_claim(spec)?;
    if connectors.is_empty() {
        return Ok(vec![]);
    }
    reclaim_expired(tx).await?;

    let live = live_leases(tx).await?;
    let budget = (spec.max_inflight - live).clamp(0, spec.limit);
    if budget == 0 {
        return Ok(vec![]);
    }
    let rows = tx
        .query_all(rowutil::stmt(
            "WITH c AS (\
               SELECT effect_id FROM external_effects \
               WHERE state = 'APPROVED' AND due_at <= NOW() \
                 AND NOT cancellation_requested \
                 AND connector = ANY($4::text[]) \
               ORDER BY due_at, effect_id \
               FOR UPDATE SKIP LOCKED LIMIT $1) \
             UPDATE external_effects e SET \
               state = 'CLAIMED', lease_owner = $2, \
               lease_expiry = NOW() + ($3 || 'ms')::interval, \
               fencing = e.fencing + 1, last_attempt_at = NOW(), \
               last_checked_at = NOW(), updated_at = NOW() \
             FROM c WHERE e.effect_id = c.effect_id \
             RETURNING e.effect_id::text AS effect_id",
            vec![
                budget.into(),
                spec.worker.clone().into(),
                spec.lease_ms.to_string().into(),
                connectors.to_vec().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id = req_uuid(opt_str(row, "effect_id")?, "effect_id")?;
        out.push(
            get(tx, id)
                .await?
                .ok_or_else(|| JobsError::dependency("claimed_effect_vanished"))?,
        );
    }
    Ok(out)
}

/// Expired CLAIMED/SUBMITTED leases: idempotent → re-queue under the same
/// identity; non-idempotent → park. Returns the parked effect ids.
async fn reclaim_expired(tx: &DatabaseTransaction) -> Result<Vec<Uuid>, JobsError> {
    // The sweep must know each expired row's idempotency — read then write.
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT effect_id::text AS effect_id, idempotent, entity_id::text AS entity_id \
             FROM external_effects \
             WHERE state IN ('CLAIMED','SUBMITTED') AND lease_expiry <= NOW() \
             FOR UPDATE SKIP LOCKED",
            vec![],
        ))
        .await
        .map_err(JobsError::storage)?;
    let mut parked = Vec::new();
    for row in &rows {
        let id = req_uuid(opt_str(row, "effect_id")?, "effect_id")?;
        let idempotent: bool = row.try_get("", "idempotent")?;
        let entity_id = req_uuid(opt_str(row, "entity_id")?, "entity_id")?;
        if idempotent {
            tx.execute(rowutil::stmt(
                "UPDATE external_effects SET \
                   state = 'APPROVED', due_at = NOW(), fencing = fencing + 1, \
                   lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
                 WHERE effect_id = $1::uuid",
                vec![id.to_string().into()],
            ))
            .await
            .map_err(JobsError::storage)?;
        } else {
            tx.execute(rowutil::stmt(
                "UPDATE external_effects SET \
                   state = 'OUTCOME_UNKNOWN', reconciliation = 'PARKED', \
                   fencing = fencing + 1, lease_owner = NULL, lease_expiry = NULL, \
                   updated_at = NOW() \
                 WHERE effect_id = $1::uuid",
                vec![id.to_string().into()],
            ))
            .await
            .map_err(JobsError::storage)?;
            outbox::dead_letter_in_tx(
                tx,
                DeadLetterSource::Effect,
                id,
                "outcome_unknown",
                &Failure {
                    class: FailureClass::Permanent,
                    code: "OUTCOME_UNKNOWN".to_string(),
                    reason:
                        "expired lease on a non-idempotent dispatch — outcome cannot be established"
                            .to_string(),
                },
                Some(entity_id),
                &[],
            )
            .await?;
            parked.push(id);
        }
    }
    Ok(parked)
}

async fn live_leases(tx: &DatabaseTransaction) -> Result<i64, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM external_effects \
             WHERE state IN ('CLAIMED','SUBMITTED') AND lease_expiry > NOW()",
            vec![],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::dependency("inflight_count"))?;
    let n: String = row.try_get("", "n")?;
    n.parse()
        .map_err(|_| JobsError::dependency("inflight_count_decode"))
}

/// CLAIMED → SUBMITTED — the adapter dispatched and the provider accepted
/// the envelope (its reference recorded). Fenced.
pub async fn mark_submitted(
    tx: &DatabaseTransaction,
    effect_id: Uuid,
    lease: &Lease,
    provider_ref: &str,
) -> Result<(), JobsError> {
    check_token(provider_ref, "provider_ref", 256)?;
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE external_effects SET state = 'SUBMITTED', provider_ref = $4, \
               last_checked_at = NOW(), updated_at = NOW() \
             WHERE effect_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state = 'CLAIMED'",
            vec![
                effect_id.to_string().into(),
                lease.owner.clone().into(),
                lease.fencing.into(),
                provider_ref.to_string().into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 0 {
        return Err(JobsError::lease_lost("external_effects", effect_id));
    }
    Ok(())
}

/// CLAIMED|SUBMITTED → CONFIRMED — the provider's authoritative result is
/// recorded. Fenced terminal write.
pub async fn confirm(
    tx: &DatabaseTransaction,
    effect_id: Uuid,
    lease: &Lease,
    provider_ref: Option<&str>,
    evidence: Option<serde_json::Value>,
) -> Result<(), JobsError> {
    if let Some(ev) = &evidence {
        if ev.to_string().len() > MAX_JSON_BYTES {
            return Err(JobsError::forbidden("evidence_bound"));
        }
    }
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE external_effects SET state = 'CONFIRMED', \
               provider_ref = COALESCE($4, provider_ref), \
               response_evidence = $5::jsonb, last_checked_at = NOW(), \
               completed_at = NOW(), lease_owner = NULL, lease_expiry = NULL, \
               updated_at = NOW() \
             WHERE effect_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state IN ('CLAIMED','SUBMITTED')",
            vec![
                effect_id.to_string().into(),
                lease.owner.clone().into(),
                lease.fencing.into(),
                provider_ref.map(|s| s.to_string()).into(),
                evidence.map(|e| e.to_string()).into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 0 {
        return Err(JobsError::lease_lost("external_effects", effect_id));
    }
    Ok(())
}

/// A recorded failed dispatch. Retryable → APPROVED with backoff;
/// permanent or attempts-exhausted → FAILED + `dead_letters` entry +
/// outbox event — same fenced tx.
pub async fn fail(
    tx: &DatabaseTransaction,
    effect_id: Uuid,
    lease: &Lease,
    failure: &Failure,
) -> Result<FinalizeKind, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT attempts, max_attempts, entity_id::text AS entity_id \
             FROM external_effects WHERE effect_id = $1::uuid",
            vec![effect_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::not_found("external_effects", effect_id))?;
    let attempts: i32 = row.try_get("", "attempts")?;
    let max_attempts: i32 = row.try_get("", "max_attempts")?;
    let entity_id = req_uuid(opt_str(&row, "entity_id")?, "entity_id")?;
    let next_attempts = attempts + 1;
    let dead = failure.class == FailureClass::Permanent || next_attempts >= max_attempts;

    let (sql, kind) = if dead {
        (
            "UPDATE external_effects SET \
               state = 'FAILED', attempts = $4, last_error_code = $5, \
               last_error_reason = $6, completed_at = NOW(), \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE effect_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state IN ('CLAIMED','SUBMITTED')",
            FinalizeKind::DeadLettered,
        )
    } else {
        (
            "UPDATE external_effects SET \
               state = 'APPROVED', attempts = $4, due_at = NOW() + ($5 || 'ms')::interval, \
               last_error_code = $6, last_error_reason = $7, \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE effect_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state IN ('CLAIMED','SUBMITTED')",
            FinalizeKind::RetryScheduled,
        )
    };

    let mut params = vec![
        effect_id.to_string().into(),
        lease.owner.clone().into(),
        lease.fencing.into(),
        next_attempts.into(),
    ];
    if dead {
        params.push(failure.code.clone().into());
        params.push(rowutil::truncate(&failure.reason, 512).into());
    } else {
        params.push(backoff_ms(effect_id, next_attempts).to_string().into());
        params.push(failure.code.clone().into());
        params.push(rowutil::truncate(&failure.reason, 512).into());
    }

    let res = tx
        .execute(rowutil::stmt(sql, params))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 0 {
        return Err(JobsError::lease_lost("external_effects", effect_id));
    }

    if dead {
        let reason = if failure.class == FailureClass::Permanent {
            "permanent_failure"
        } else {
            "attempts_exhausted"
        };
        outbox::dead_letter_in_tx(
            tx,
            DeadLetterSource::Effect,
            effect_id,
            reason,
            failure,
            Some(entity_id),
            &[],
        )
        .await?;
    }
    Ok(kind)
}

/// The adapter cannot establish the outcome (§7.3): idempotent ops return
/// to APPROVED under the SAME provider key; non-idempotent ops park —
/// `OUTCOME_UNKNOWN` + `reconciliation='PARKED'` + a dead-letter record.
/// Parked rows are never claimable; only `reconcile` resolves them.
/// Fenced.
pub async fn report_ambiguous(
    tx: &DatabaseTransaction,
    effect_id: Uuid,
    lease: &Lease,
    evidence: Option<serde_json::Value>,
) -> Result<FinalizeKind, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT idempotent, entity_id::text AS entity_id FROM external_effects \
             WHERE effect_id = $1::uuid",
            vec![effect_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?
        .ok_or_else(|| JobsError::not_found("external_effects", effect_id))?;
    let idempotent: bool = row.try_get("", "idempotent")?;
    let entity_id = req_uuid(opt_str(&row, "entity_id")?, "entity_id")?;

    let res = if idempotent {
        // Safely retryable — returns to APPROVED under the SAME provider
        // idempotency key (never regenerated).
        tx.execute(rowutil::stmt(
            "UPDATE external_effects SET \
               state = 'APPROVED', due_at = NOW() + ($4 || 'ms')::interval, \
               response_evidence = COALESCE($5::jsonb, response_evidence), \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE effect_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state IN ('CLAIMED','SUBMITTED')",
            vec![
                effect_id.to_string().into(),
                lease.owner.clone().into(),
                lease.fencing.into(),
                backoff_ms(effect_id, 1).to_string().into(),
                evidence.map(|e| e.to_string()).into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?
    } else {
        // Not safely retryable — the outcome cannot be established, so the
        // row parks: OUTCOME_UNKNOWN is never claimable, and the park
        // leaves an actionable dead-letter record (§7.2/§7.3).
        tx.execute(rowutil::stmt(
            "UPDATE external_effects SET \
               state = 'OUTCOME_UNKNOWN', reconciliation = 'PARKED', \
               response_evidence = COALESCE($4::jsonb, response_evidence), \
               lease_owner = NULL, lease_expiry = NULL, updated_at = NOW() \
             WHERE effect_id = $1::uuid AND lease_owner = $2 AND fencing = $3 \
               AND state IN ('CLAIMED','SUBMITTED')",
            vec![
                effect_id.to_string().into(),
                lease.owner.clone().into(),
                lease.fencing.into(),
                evidence.map(|e| e.to_string()).into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?
    };
    if res.rows_affected() == 0 {
        return Err(JobsError::lease_lost("external_effects", effect_id));
    }
    if idempotent {
        return Ok(FinalizeKind::RetryScheduled);
    }
    outbox::dead_letter_in_tx(
        tx,
        DeadLetterSource::Effect,
        effect_id,
        "outcome_unknown",
        &Failure {
            class: FailureClass::Permanent,
            code: "OUTCOME_UNKNOWN".to_string(),
            reason: "dispatch outcome could not be established — parked for reconciliation"
                .to_string(),
        },
        Some(entity_id),
        &[],
    )
    .await?;
    Ok(FinalizeKind::Parked)
}

/// Cancellation request (§7.2): pre-claim cancels outright (never
/// dispatches); post-claim flags the request — the eventual recorded
/// result stays authoritative.
pub async fn request_cancel(
    tx: &DatabaseTransaction,
    effect_id: Uuid,
    cancellation_ref: &str,
) -> Result<EffectState, JobsError> {
    check_token(cancellation_ref, "cancellation_ref", MAX_KEY_LEN)?;
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE external_effects SET state = 'CANCELLED', \
               cancellation_requested = TRUE, cancellation_ref = $2, \
               completed_at = NOW(), updated_at = NOW() \
             WHERE effect_id = $1::uuid AND state IN ('PREPARED','APPROVED')",
            vec![effect_id.to_string().into(), cancellation_ref.into()],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 1 {
        return Ok(EffectState::Cancelled);
    }
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE external_effects SET cancellation_requested = TRUE, \
               cancellation_ref = $2, updated_at = NOW() \
             WHERE effect_id = $1::uuid AND state IN ('CLAIMED','SUBMITTED','OUTCOME_UNKNOWN')",
            vec![effect_id.to_string().into(), cancellation_ref.into()],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 1 {
        let existing = get(tx, effect_id)
            .await?
            .ok_or_else(|| JobsError::not_found("external_effects", effect_id))?;
        return Ok(existing.state);
    }
    let existing = get(tx, effect_id)
        .await?
        .ok_or_else(|| JobsError::not_found("external_effects", effect_id))?;
    Ok(existing.state)
}

/// How a parked effect resolves — the recorded disposition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileAction {
    /// The provider confirmed it — terminal success.
    Confirmed,
    /// The provider never ran it / definitively refused — terminal failure.
    Failed,
    /// Re-drive it (the operator has established a fresh dispatch is safe).
    Redrive,
}

/// Resolve an `OUTCOME_UNKNOWN` row — an actor decision, not a lease: only
/// parked rows are eligible; the disposition is recorded and the matching
/// dead-letter entry resolves with it. Fenced by state, not lease owner.
pub async fn reconcile(
    tx: &DatabaseTransaction,
    effect_id: Uuid,
    action: ReconcileAction,
    resolution_ref: &str,
) -> Result<EffectState, JobsError> {
    check_token(resolution_ref, "resolution_ref", MAX_KEY_LEN)?;
    let (new_state, resolution, resolved_state) = match action {
        ReconcileAction::Confirmed => ("CONFIRMED", "RECONCILED", EffectState::Confirmed),
        ReconcileAction::Failed => ("FAILED", "RECONCILED", EffectState::Failed),
        ReconcileAction::Redrive => ("APPROVED", "REDRIVEN", EffectState::Approved),
    };
    let res = tx
        .execute(rowutil::stmt(
            "UPDATE external_effects SET \
               state = $2::effect_state, reconciliation = $3, due_at = NOW(), \
               lease_owner = NULL, lease_expiry = NULL, \
               completed_at = CASE WHEN $2 IN ('CONFIRMED','FAILED') THEN NOW() ELSE completed_at END, \
               updated_at = NOW() \
             WHERE effect_id = $1::uuid AND state = 'OUTCOME_UNKNOWN'",
            vec![
                effect_id.to_string().into(),
                new_state.into(),
                resolution.into(),
            ],
        ))
        .await
        .map_err(JobsError::storage)?;
    if res.rows_affected() == 0 {
        return Err(JobsError::version_conflict("external_effects", effect_id));
    }
    // Close the parking dead-letter with the same disposition.
    let dedupe = format!("EFFECT:{effect_id}");
    tx.execute(rowutil::stmt(
        "UPDATE dead_letters SET resolved_at = NOW(), resolution = $2 \
         WHERE dedupe_key = $1 AND resolved_at IS NULL",
        vec![dedupe.into(), resolution_ref.to_string().into()],
    ))
    .await
    .map_err(JobsError::storage)?;
    Ok(resolved_state)
}

/// Read one effect row.
pub async fn get(
    tx: &DatabaseTransaction,
    effect_id: Uuid,
) -> Result<Option<ExternalEffectRow>, JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!("SELECT {COLUMNS} FROM external_effects WHERE effect_id = $1::uuid"),
            vec![effect_id.to_string().into()],
        ))
        .await
        .map_err(JobsError::storage)?;
    row.map(|r| decode(&r)).transpose()
}

const COLUMNS: &str = "effect_id::text AS effect_id, execution_key, connector, operation, \
 contract_version, entity_id::text AS entity_id, command_id::text AS command_id, \
 command_effect_id::text AS command_effect_id, destination_digest, payload_digest, \
 destination::text AS destination, payload::text AS payload, provider_idempotency_key, \
 provider_ref, state::text AS state, idempotent, attempts, max_attempts, due_at, \
 lease_owner, lease_expiry, fencing, cancellation_requested, cancellation_ref, \
 approval_ref, last_attempt_at, last_checked_at, response_evidence::text AS response_evidence, \
 last_error_code, last_error_reason, reconciliation, completed_at";

fn decode(row: &sea_orm::QueryResult) -> Result<ExternalEffectRow, JobsError> {
    let state_raw = opt_str(row, "state")?.unwrap_or_default();
    Ok(ExternalEffectRow {
        effect_id: req_uuid(opt_str(row, "effect_id")?, "effect_id")?,
        execution_key: req_str(row, "execution_key")?,
        connector: req_str(row, "connector")?,
        operation: req_str(row, "operation")?,
        contract_version: row.try_get("", "contract_version")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        command_id: opt_uuid(opt_str(row, "command_id")?, "command_id")?,
        command_effect_id: opt_uuid(opt_str(row, "command_effect_id")?, "command_effect_id")?,
        destination_digest: req_str(row, "destination_digest")?,
        payload_digest: req_str(row, "payload_digest")?,
        destination: opt_json(opt_str(row, "destination")?),
        payload: opt_json(opt_str(row, "payload")?),
        provider_idempotency_key: req_str(row, "provider_idempotency_key")?,
        provider_ref: opt_str(row, "provider_ref")?,
        state: EffectState::parse(&state_raw)
            .ok_or_else(|| JobsError::dependency("effect_state_decode"))?,
        idempotent: row.try_get("", "idempotent")?,
        attempts: row.try_get("", "attempts")?,
        max_attempts: row.try_get("", "max_attempts")?,
        due_at: ts(row, "due_at"),
        lease_owner: opt_str(row, "lease_owner")?,
        lease_expiry: ts(row, "lease_expiry"),
        fencing: row.try_get("", "fencing")?,
        cancellation_requested: row.try_get("", "cancellation_requested")?,
        cancellation_ref: opt_str(row, "cancellation_ref")?,
        approval_ref: opt_str(row, "approval_ref")?,
        last_attempt_at: ts(row, "last_attempt_at"),
        last_checked_at: ts(row, "last_checked_at"),
        response_evidence: opt_json(opt_str(row, "response_evidence")?),
        last_error_code: opt_str(row, "last_error_code")?,
        last_error_reason: opt_str(row, "last_error_reason")?,
        reconciliation: opt_str(row, "reconciliation")?,
        completed_at: ts(row, "completed_at"),
    })
}
