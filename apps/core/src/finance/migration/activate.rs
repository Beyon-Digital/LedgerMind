//! Activation + rollback + resume (§18.1.6, §18.4).
//!
//! * `activate` — the capability flip: requires a PASS parity report AND
//!   a consumed P10 approval bound to this operation's intent digest. The
//!   flip touches only `migration_state` flags — additive tables stay.
//! * `rollback` — pre-activation only: disables the capability surface
//!   (state → ROLLED_BACK, profile → MAPPED) and cancels pending batch
//!   jobs. NEVER deletes posted rows, truncates a projection, or drops a
//!   populated table (§18.4).
//! * `resume` — restores a FAILED operation to `resume_state` and bumps
//!   `driver_epoch` so the next batch jobs mint under fresh dedupe keys.

use sea_orm::ConnectionTrait;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::approve;
use super::digest;
use super::error::MigrationError;
use super::fence;
use super::operation;
use super::rowutil;
use super::types::{MigrationOperation, OperationState};
use crate::finance::commands::uow::Invocation;
use crate::finance::jobs;
use crate::finance::jobs::NewJob;
use crate::finance::workflow::approval;
use crate::finance::workflow::types::ObservedFacts;

/// Gate activation — two admitted shapes:
/// * `APPROVED_FOR_CUTOVER` (§7 path): the recorded `migration.approve`
///   binding is re-derived from live state — changed input (watermark,
///   stream digest, parity report, schema head, build id) invalidates
///   the approval and fails the op durably rather than proceeding.
/// * `VERIFIED` (§18 legacy path): the calling command must carry a
///   workflow approval bound to the activation intent digest, verified
///   and consumed inside this same UoW (§8.2).
///
/// Both paths flip the profile and, on the §7 path, retire the write
/// fence — serialized with activation so a process that ignores flags
/// still cannot write legacy rows after the flip (the fence now denies
/// everything non-canonical rather than opening up).
///
/// The verdict distinguishes success from the stale-approval denial:
/// the denial marks the op FAILED inside this same transaction, so it
/// must COMMIT (the same convention as `verify`'s FAIL verdict) — an
/// `Err` would roll the durable BLOCKED record back.
pub enum ActivateVerdict {
    Activated,
    ApprovalStale,
}

pub async fn activate(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    op: &MigrationOperation,
) -> Result<ActivateVerdict, MigrationError> {
    let ctx = &inv.context;
    if op.state != OperationState::Verified && op.state != OperationState::ApprovedForCutover {
        return Err(MigrationError::forbidden(format!(
            "operation_state:{}",
            op.state.as_str()
        )));
    }
    if op.latest_parity_state.as_deref() != Some("PASS") {
        return Err(MigrationError::forbidden("parity_not_passing"));
    }
    if op.state == OperationState::ApprovedForCutover {
        // §7.6: re-derive the bound coordinates — drift marks the op
        // FAILED (changed input invalidates approval, fail-closed).
        let binding = approve::latest_approval(tx, op.operation_id)
            .await?
            .ok_or_else(|| MigrationError::approval_required("approval_row_absent"))?;
        if !approve::binding_still_valid(tx, op, &binding).await? {
            operation::mark_failed(
                tx,
                op.operation_id,
                "APPROVAL_STALE",
                "cutover inputs changed since approval",
            )
            .await?;
            return Ok(ActivateVerdict::ApprovalStale);
        }
    } else {
        let approval_id = inv
            .envelope
            .approval_id
            .ok_or_else(|| MigrationError::approval_required("activation_unapproved"))?;
        let bound = digest::activation_intent_digest(
            &op.entity_id,
            &op.operation_id,
            inv.envelope.book_id.as_ref(),
        );
        let approval_row = approval::verify_binding(
            tx,
            ctx,
            inv,
            &approval_id,
            &bound,
            &ObservedFacts {
                source_version: Some(op.version),
                beneficiary_revision: None,
            },
        )
        .await
        .map_err(MigrationError::from)?;
        // Consumed inside the same UoW the flip commits in — an approval
        // cannot be consumed twice or raced past its expiry.
        approval::consume_binding(tx, ctx, inv, &approval_row)
            .await
            .map_err(MigrationError::from)?;
    }

    // Profile flip — the per-tenant capability switch (§18.1.6).
    tx.execute(rowutil::stmt(
        "UPDATE legal_entity_profile SET migration_state = 'ACTIVE', \
           version = version + 1 \
         WHERE entity_id = $1::uuid AND migration_state = 'VERIFIED'",
        vec![op.entity_id.to_string().into()],
    ))
    .await
    .map_err(MigrationError::storage)?;
    // Retire the fence in the SAME transaction as the flip — activation
    // and fence retirement are serialized; there is no gap where the
    // old writer could still land (§7.6 "serialized with the write
    // fence"). RETIRED keeps blocking legacy writes forever.
    if let Some(f) = fence::current(tx, op.entity_id).await? {
        if f.mode == "QUIESCED" {
            fence::retire(tx, op.entity_id).await?;
        }
    }
    operation::transition(
        tx,
        op.operation_id,
        &[OperationState::Verified, OperationState::ApprovedForCutover],
        OperationState::Activated,
        "activated_at = NOW(), activated_command_id = $4::uuid,",
        vec![inv.command_id.to_string().into()],
    )
    .await?;
    operation::record_step(tx, op.operation_id, "activated").await?;
    Ok(ActivateVerdict::Activated)
}

/// Pre-activation rollback — disable the capability surface without
/// touching data (§18.4). Allowed from any pre-terminal state; the
/// operation row and all classified/projections stay for audit +
/// forward-repair. The §7 restore path: LIFTS the quiesce fence (the
/// pre-activation coordinated restore — the tenant re-opens on the
/// legacy writer it never left).
pub async fn rollback(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    op: &MigrationOperation,
) -> Result<i64, MigrationError> {
    if op.state == OperationState::Activated {
        return Err(MigrationError::forbidden("activated_operation"));
    }
    if op.state == OperationState::RolledBack {
        return Ok(0); // idempotent
    }
    // Lift an engaged QUIESCED fence — post-restore, the legacy writer
    // owns the entity again. A RETIRED fence (post-activation) is
    // unreachable here: ACTIVATED states were refused above.
    if let Some(f) = fence::current(tx, op.entity_id).await? {
        if f.mode == "QUIESCED" {
            fence::lift(tx, op.entity_id).await?;
        }
    }
    // Cancel live batch jobs for this op — flag them so no later claim
    // picks them up; leased rows expire on their own (fenced).
    let cancelled = cancel_pending_jobs(tx, op.operation_id).await?;
    tx.execute(rowutil::stmt(
        "UPDATE legal_entity_profile SET migration_state = 'MAPPED', \
           version = version + 1 \
         WHERE entity_id = $1::uuid",
        vec![op.entity_id.to_string().into()],
    ))
    .await
    .map_err(MigrationError::storage)?;
    operation::transition(
        tx,
        op.operation_id,
        &[
            OperationState::Planned,
            OperationState::Preflighted,
            OperationState::Quiesced,
            OperationState::Expanded,
            OperationState::Backfilling,
            OperationState::Backfilled,
            OperationState::Verified,
            OperationState::ApprovedForCutover,
            OperationState::Failed,
        ],
        OperationState::RolledBack,
        "",
        vec![],
    )
    .await?;
    operation::record_step(tx, op.operation_id, "rolled_back").await?;
    let _ = inv;
    Ok(cancelled)
}

/// Resume a FAILED or stalled operation: restore `resume_state`, bump
/// `driver_epoch` (fresh dedupe namespace for batch jobs), and enqueue
/// the next batch job — the chain resumes from `batches_completed`.
/// Returns the enqueued job id.
pub async fn resume(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    op: &MigrationOperation,
) -> Result<Uuid, MigrationError> {
    let ctx = &inv.context;
    let restored = match op.state {
        OperationState::Failed => op.resume_state.unwrap_or(OperationState::Expanded),
        OperationState::Backfilling | OperationState::Expanded => op.state,
        other => {
            return Err(MigrationError::forbidden(format!(
                "resume_state:{}",
                other.as_str()
            )))
        }
    };
    let epoch = op.driver_epoch + 1;
    let next_seq = op.batches_completed + 1;
    tx.execute(rowutil::stmt(
        "UPDATE migration_operations SET state = $2, driver_epoch = $3, \
           failure_code = NULL, failure_reason = NULL, resume_state = NULL, \
           version = version + 1, updated_at = NOW() \
         WHERE operation_id = $1::uuid",
        vec![
            op.operation_id.to_string().into(),
            restored.as_str().into(),
            epoch.into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;
    // Only the backfill phase owns the batch chain — resuming into an
    // earlier stage (PLANNED/PREFLIGHTED/QUIESCED) or a terminal-check
    // stage (BACKFILLED/VERIFIED) must NOT re-seed jobs: the operator
    // re-issues the stage command.
    if !matches!(
        restored,
        OperationState::Expanded | OperationState::Backfilling
    ) {
        return Ok(Uuid::nil());
    }
    let outcome = jobs::queue::enqueue(
        tx,
        &ctx.tenant_id(),
        &NewJob {
            handler: digest::BACKFILL_JOB_HANDLER.to_string(),
            handler_version: 1,
            dedupe_key: digest::batch_job_dedupe_key(&op.operation_id, epoch, next_seq),
            input: serde_json::json!({
                "operation_id": op.operation_id.to_string(),
                "batch_seq": next_seq,
            }),
            entity_id: op.entity_id,
            book_id: op.book_id,
            command_id: Some(inv.command_id),
            effect_id: None,
            due_at: None,
            max_attempts: 3,
            correlation_id: ctx.correlation_id().map(|s| s.to_string()),
            causation_id: Some(inv.command_id.to_string()),
        },
    )
    .await
    .map_err(MigrationError::from)?;
    Ok(outcome.job_id)
}

/// Flag every live `migration-backfill:{op}:*` job for cancellation.
/// `request_cancel` marks QUEUED rows unclaimable; LEASED rows finish
/// their lease untouched (fenced expiry reclaims them).
async fn cancel_pending_jobs(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
) -> Result<i64, MigrationError> {
    let prefix = format!("migration-backfill:{operation_id}:%");
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT job_id::text AS job_id FROM jobs \
             WHERE dedupe_key LIKE $1 AND state IN ('QUEUED','LEASED')",
            vec![prefix.into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    let mut cancelled = 0i64;
    for row in &rows {
        let id: String = row.try_get("", "job_id").map_err(MigrationError::storage)?;
        let job_id =
            Uuid::parse_str(&id).map_err(|_| MigrationError::dependency("job_id_decode"))?;
        jobs::queue::request_cancel(tx, job_id)
            .await
            .map_err(MigrationError::from)?;
        cancelled += 1;
    }
    Ok(cancelled)
}
