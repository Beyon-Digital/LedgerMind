//! The `migration_operations` ledger — per-tenant operation lifecycle,
//! the resume anchor for every phase (§18.1). Follows P03's proven
//! pattern: durable row, `completed_steps` checkpoint log, explicit
//! `version` column for optimistic transitions — but P11's anchor is the
//! row itself (`SELECT … FOR UPDATE`) rather than advisory xact locks,
//! because every mutation already runs inside a `uow::execute` tenant
//! transaction and the operation row IS the contested resource.

use sea_orm::{DatabaseTransaction, QueryResult};
use sea_orm::ConnectionTrait;
use uuid::Uuid;

use super::digest;
use super::error::MigrationError;
use super::rowutil::{self, opt_str, opt_uuid, req_i32, req_i64, req_str, req_uuid, ts};
use super::types::{MigrationOperation, NewMigrationOperation, OperationState};

const COLUMNS: &str = "operation_id::text AS operation_id, entity_id::text AS entity_id, \
     kind, migration_key, state, resume_state, completed_steps, book_id::text AS book_id, \
     batch_size::text AS batch_size, source_high_water::text AS source_high_water, plan_source_digest, \
     source_cursor::text AS source_cursor, batches_completed::text AS batches_completed, \
     driver_epoch::text AS driver_epoch, processed_count::text AS processed_count, \
     mapped_count::text AS mapped_count, accounted_count::text AS accounted_count, \
     unsupported_count::text AS unsupported_count, \
     needs_review_count::text AS needs_review_count, \
     latest_parity_report_id::text AS latest_parity_report_id, latest_parity_state, \
     replay_principal_id::text AS replay_principal_id, \
     activated_command_id::text AS activated_command_id, failure_code, failure_reason, \
     activated_at, created_at, updated_at, version::text AS version";

fn decode(row: &QueryResult) -> Result<MigrationOperation, MigrationError> {
    let completed_steps: Vec<String> = row
        .try_get("", "completed_steps")
        .map_err(MigrationError::storage)?;
    Ok(MigrationOperation {
        operation_id: req_uuid(opt_str(row, "operation_id")?, "operation_id")?,
        entity_id: req_uuid(opt_str(row, "entity_id")?, "entity_id")?,
        kind: req_str(row, "kind")?,
        migration_key: req_str(row, "migration_key")?,
        state: OperationState::parse(&req_str(row, "state")?)
            .ok_or_else(|| MigrationError::dependency("state_decode"))?,
        resume_state: opt_str(row, "resume_state")?
            .map(|s| {
                OperationState::parse(&s)
                    .ok_or_else(|| MigrationError::dependency("resume_state_decode"))
            })
            .transpose()?,
        completed_steps,
        book_id: opt_uuid(opt_str(row, "book_id")?, "book_id")?,
        batch_size: req_i32(row, "batch_size")?,
        source_high_water: req_i64(row, "source_high_water")?,
        plan_source_digest: opt_str(row, "plan_source_digest")?,
        source_cursor: req_i64(row, "source_cursor")?,
        batches_completed: req_i64(row, "batches_completed")?,
        driver_epoch: req_i64(row, "driver_epoch")?,
        processed_count: req_i64(row, "processed_count")?,
        mapped_count: req_i64(row, "mapped_count")?,
        accounted_count: req_i64(row, "accounted_count")?,
        unsupported_count: req_i64(row, "unsupported_count")?,
        needs_review_count: req_i64(row, "needs_review_count")?,
        latest_parity_report_id: opt_uuid(
            opt_str(row, "latest_parity_report_id")?,
            "latest_parity_report_id",
        )?,
        latest_parity_state: opt_str(row, "latest_parity_state")?,
        replay_principal_id: opt_uuid(opt_str(row, "replay_principal_id")?, "replay_principal_id")?,
        activated_command_id: opt_uuid(
            opt_str(row, "activated_command_id")?,
            "activated_command_id",
        )?,
        failure_code: opt_str(row, "failure_code")?,
        failure_reason: opt_str(row, "failure_reason")?,
        activated_at: ts(row, "activated_at"),
        created_at: ts(row, "created_at"),
        updated_at: ts(row, "updated_at"),
        version: req_i64(row, "version")?,
    })
}

/// Read the operation row (no lock — callers that mutate use
/// `get_for_update`).
pub async fn get(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
) -> Result<Option<MigrationOperation>, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!(
                "SELECT {COLUMNS} FROM migration_operations WHERE operation_id = $1::uuid"
            ),
            vec![operation_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    row.map(|r| decode(&r)).transpose()
}

/// Read + lock the operation row — serializes every phase transition and
/// batch claim on the contested resource inside the command's own
/// transaction.
pub async fn get_for_update(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
) -> Result<Option<MigrationOperation>, MigrationError> {
    let row = tx
        .query_one(rowutil::stmt(
            &format!(
                "SELECT {COLUMNS} FROM migration_operations WHERE operation_id = $1::uuid \
                 FOR UPDATE"
            ),
            vec![operation_id.to_string().into()],
        ))
        .await
        .map_err(MigrationError::storage)?;
    row.map(|r| decode(&r)).transpose()
}

/// Open the operation ledger — deterministic `operation_id` means a
/// re-open with the same `migration_key` adopts the existing row instead
/// of duplicating it. Returns `(operation, created)`.
pub async fn open(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    input: &NewMigrationOperation,
) -> Result<(MigrationOperation, bool), MigrationError> {
    if input.batch_size <= 0 {
        return Err(MigrationError::forbidden("batch_size_nonpositive"));
    }
    let operation_id = digest::operation_identity(
        &entity_id,
        digest::LEGACY_BACKFILL_KIND,
        &input.migration_key,
    );
    tx.execute(rowutil::stmt(
        "INSERT INTO migration_operations \
           (operation_id, entity_id, kind, migration_key, batch_size) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5) \
         ON CONFLICT (operation_id) DO NOTHING",
        vec![
            operation_id.to_string().into(),
            entity_id.to_string().into(),
            digest::LEGACY_BACKFILL_KIND.into(),
            input.migration_key.clone().into(),
            input.batch_size.into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;
    match get_for_update(tx, operation_id).await? {
        Some(op) => {
            if op.state == OperationState::RolledBack {
                return Err(MigrationError::idempotency_conflict(
                    "migration_operation_rolled_back",
                    operation_id,
                ));
            }
            let created = op.state == OperationState::Planned && op.completed_steps.is_empty();
            Ok((op, created))
        }
        None => Err(MigrationError::dependency("operation_insert_vanished")),
    }
}

/// Record a completed step idempotently (the resume anchor — a re-run
/// phase skips work its step row already proves).
pub async fn record_step(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
    step: &str,
) -> Result<(), MigrationError> {
    tx.execute(rowutil::stmt(
        "UPDATE migration_operations SET \
           completed_steps = CASE WHEN completed_steps @> ARRAY[$2]::text[] \
                                  THEN completed_steps \
                                  ELSE completed_steps || $2 END, \
           version = version + 1, updated_at = NOW() \
         WHERE operation_id = $1::uuid",
        vec![operation_id.to_string().into(), step.into()],
    ))
    .await
    .map_err(MigrationError::storage)?;
    Ok(())
}

/// Idempotent step check.
pub fn completed(op: &MigrationOperation, step: &str) -> bool {
    op.completed_steps.iter().any(|s| s == step)
}

/// Advance the state machine — the only legal transitions are the ones
/// the operator's phases make, so a replayed or out-of-order command is a
/// FORBIDDEN, not silent drift. `extra_set` is a trusted SQL fragment
/// appended to the SET list (internal callers only — never user text).
pub async fn transition(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
    from: &[OperationState],
    to: OperationState,
    extra_set: &str,
    extra_params: Vec<sea_orm::Value>,
) -> Result<MigrationOperation, MigrationError> {
    let from_states: Vec<sea_orm::Value> = from
        .iter()
        .map(|s| sea_orm::Value::from(s.as_str().to_string()))
        .collect();
    let mut params: Vec<sea_orm::Value> = vec![
        operation_id.to_string().into(),
        to.as_str().into(),
        sea_orm::Value::Array(
            sea_orm::sea_query::ArrayType::String,
            Some(Box::new(from_states)),
        ),
    ];
    params.extend(extra_params);
    let res = tx
        .execute(rowutil::stmt(
            &format!(
                "UPDATE migration_operations SET state = $2, {extra_set} \
                   version = version + 1, updated_at = NOW() \
                 WHERE operation_id = $1::uuid AND state = ANY($3::text[])"
            ),
            params,
        ))
        .await
        .map_err(MigrationError::storage)?;
    if res.rows_affected() == 0 {
        return Err(MigrationError::forbidden(format!(
            "operation_state_transition:{operation_id}"
        )));
    }
    get_for_update(tx, operation_id)
        .await?
        .ok_or_else(|| MigrationError::dependency("transition_vanished"))
}

/// Mark a failed phase — the row keeps `resume_state` so the next
/// `resume` restores exactly the phase that failed.
pub async fn mark_failed(
    tx: &DatabaseTransaction,
    operation_id: Uuid,
    code: &str,
    reason: &str,
) -> Result<(), MigrationError> {
    tx.execute(rowutil::stmt(
        "UPDATE migration_operations SET \
           resume_state = state, state = 'FAILED', \
           failure_code = $2, failure_reason = $3, \
           version = version + 1, updated_at = NOW() \
         WHERE operation_id = $1::uuid",
        vec![
            operation_id.to_string().into(),
            code.into(),
            reason.into(),
        ],
    ))
    .await
    .map_err(MigrationError::storage)?;
    Ok(())
}
