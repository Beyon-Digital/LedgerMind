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

use sea_orm::DatabaseTransaction;
use sea_orm::ConnectionTrait;
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::operation;
use super::rowutil;
use super::types::{MigrationOperation, OperationState};
use crate::finance::commands::uow::Invocation;
use crate::finance::jobs;
use crate::finance::jobs::NewJob;
use crate::finance::workflow::approval;
use crate::finance::workflow::types::ObservedFacts;

/// Gate activation — the operation must be VERIFIED with a PASS parity
/// report and the calling command must carry an approval bound to this
/// operation's activation intent. `verify_binding` + `consume_binding`
/// run inside the same UoW so an approval cannot be consumed twice or
/// raced past its expiry (§8.2).
pub async fn activate(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    op: &MigrationOperation,
) -> Result<(), MigrationError> {
    let ctx = &inv.context;
    if op.state != OperationState::Verified {
        return Err(MigrationError::forbidden(format!(
            "operation_state:{}",
            op.state.as_str()
        )));
    }
    if op.latest_parity_state.as_deref() != Some("PASS") {
        return Err(MigrationError::forbidden("parity_not_passing"));
    }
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

    // Profile flip — the per-tenant capability switch (§18.1.6).
    tx.execute(rowutil::stmt(
        "UPDATE legal_entity_profile SET migration_state = 'ACTIVE', \
           version = version + 1 \
         WHERE entity_id = $1::uuid AND migration_state = 'VERIFIED'",
        vec![op.entity_id.to_string().into()],
    ))
    .await
    .map_err(MigrationError::storage)?;
    operation::transition(
        tx,
        op.operation_id,
        &[OperationState::Verified],
        OperationState::Activated,
        "activated_at = NOW(), activated_command_id = $4::uuid,",
        vec![inv.command_id.to_string().into()],
    )
    .await?;
    operation::record_step(tx, op.operation_id, "activated").await?;
    approval::consume_binding(tx, ctx, inv, &approval_row)
        .await
        .map_err(MigrationError::from)?;
    Ok(())
}

/// Pre-activation rollback — disable the capability surface without
/// touching data (§18.4). Allowed from any pre-terminal state; the
/// operation row and all classified/projections stay for audit +
/// forward-repair.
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
            OperationState::Expanded,
            OperationState::Backfilling,
            OperationState::Backfilled,
            OperationState::Verified,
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
        OperationState::Failed => op
            .resume_state
            .unwrap_or(OperationState::Expanded),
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
        let id: String = row
            .try_get("", "job_id")
            .map_err(MigrationError::storage)?;
        let job_id = Uuid::parse_str(&id)
            .map_err(|_| MigrationError::dependency("job_id_decode"))?;
        jobs::queue::request_cancel(tx, job_id)
            .await
            .map_err(MigrationError::from)?;
        cancelled += 1;
    }
    Ok(cancelled)
}
