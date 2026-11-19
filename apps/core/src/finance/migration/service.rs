//! Public surface — every step is a `uow::execute` command with a
//! receipt; backfill batches run as leased P08 jobs.
//!
//! Commands (command_type strings):
//!   `migration.open`       — plan + ledger row (deterministic id).
//!   `migration.backup`     — coherent recovery-set manifest (§7.1).
//!   `migration.rehearse_restore` — scratch-schema restore rehearsal.
//!   `migration.preflight`  — admission battery + dry-run diff.
//!   `migration.quiesce`    — engage the write fence + checkpoint work.
//!   `migration.expand`     — additive expand + replay principal.
//!   `migration.backfill.batch` — one bounded batch (jobs-driven).
//!   `migration.verify`     — parity computation + evidence + PASS/FAIL.
//!   `migration.external_scan` — parked provider-effect report (§7.3).
//!   `migration.approve`    — governed approval bound to live inputs.
//!   `migration.activate`   — approval-bound capability flip.
//!   `migration.postcheck`  — post-activation verification battery.
//!   `migration.status`     — member-visible read-only inspection.
//!   `migration.rollback`   — pre-activation capability disable (§18.4).
//!   `migration.resume`     — epoch bump + re-seed the batch chain.
//!
//! Every mutating command requires the `migration:operate` capability —
//! the operator plane. `migration.status` stays member-readable (§7:
//! "ordinary owners may inspect authorized status"). Agents/tenants can
//! never reach the mutating surface.
//!
//! The driver `run_backfill_once` claims `migration.backfill.batch` jobs
//! under a lease, runs each as a UoW command (receipted), then finalizes
//! fenced — mirroring `jobs::worker::run_jobs_once` but handler-scoped so
//! other queues' rows are untouched.

use sea_orm::ConnectionTrait;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::backfill;
use super::digest;
use super::error::MigrationError;
use super::expand;
use super::operation;
use super::replay;
use super::rowutil;
use super::types::{BatchRun, NewMigrationOperation, OperationState};
use super::{activate, approve, external, fence, postcheck, preflight, recovery, status, verify};
use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{open_routing_target, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, SourceRef};
use crate::finance::commands::types::HandlerOutcome;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::error as vocab;
use crate::finance::jobs::{self, ClaimSpec, Failure, FailureClass, JobRow, Lease};

pub const OPEN_OPERATION: &str = "migration.open";
pub const BACKUP_OPERATION: &str = "migration.backup";
pub const REHEARSE_OPERATION: &str = "migration.rehearse_restore";
pub const PREFLIGHT_OPERATION: &str = "migration.preflight";
pub const QUIESCE_OPERATION: &str = "migration.quiesce";
pub const EXPAND_OPERATION: &str = "migration.expand";
pub const BACKFILL_OPERATION: &str = "migration.backfill.batch";
pub const VERIFY_OPERATION: &str = "migration.verify";
pub const EXTERNAL_SCAN_OPERATION: &str = "migration.external_scan";
pub const APPROVE_OPERATION: &str = "migration.approve";
pub const ACTIVATE_OPERATION: &str = "migration.activate";
pub const POSTCHECK_OPERATION: &str = "migration.postcheck";
pub const STATUS_OPERATION: &str = "migration.status";
pub const ROLLBACK_OPERATION: &str = "migration.rollback";
pub const RESUME_OPERATION: &str = "migration.resume";

/// The operator-plane scope — every mutating migration command requires
/// it in the membership's `granted_scopes`. Tenant owner/agent scope
/// sets do NOT include it (`workspaces::OWNER_SCOPES` excludes it by
/// design); an owner grants it explicitly or the run executes as the
/// migration service principal. Agents/tenants can never reach it.
pub const MIGRATION_OPERATOR_SCOPE: &str = "migration:operate";

const CONTRACT_VERSION: u32 = 1;

/// The operator gate — mutating commands only. `migration:operate` in
/// the resolved scope set, else FORBIDDEN. Status reads are open.
fn require_operator(ctx: &ResolvedExecutionContext) -> Result<(), MigrationError> {
    if ctx.has_scope(MIGRATION_OPERATOR_SCOPE) {
        Ok(())
    } else {
        Err(MigrationError::forbidden("operator_capability_required"))
    }
}

fn envelope(
    command_type: &str,
    entity_id: Uuid,
    book_id: Option<Uuid>,
    key: String,
    payload: serde_json::Value,
    correlation_id: Option<String>,
    approval_id: Option<Uuid>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: command_type.to_string(),
        contract_version: CONTRACT_VERSION,
        idempotency_key: key,
        entity_id,
        book_id, // entity-scoped surface: None; the batch command re-binds per op
        target: None,
        payload,
        source_refs: vec![],
        correlation_id,
        causation_id: None,
        approval_id,
        policy_revision: None,
        claim_id: None,
        posting: None, // replay-path work — no period FOR SHARE guards
    }
}

/// Compact operation view for command results.
fn op_payload(op: &super::types::MigrationOperation) -> serde_json::Value {
    serde_json::json!({
        "operation_id": op.operation_id.to_string(),
        "entity_id": op.entity_id.to_string(),
        "migration_key": op.migration_key,
        "state": op.state.as_str(),
        "batches_completed": op.batches_completed,
        "driver_epoch": op.driver_epoch,
    })
}

fn ok(_outcome: &'static str, result: serde_json::Value) -> HandlerOutcome {
    HandlerOutcome {
        outcome: crate::finance::commands::types::OutcomeKind::Succeeded,
        result,
        error_code: None,
        error_reason: None,
        business_ids: vec![],
        effects: vec![],
        state_before_digest: None,
        state_after_digest: None,
        audit_detail: None,
    }
}

/// `migration.open` — idempotent open (deterministic operation id, `adopt`
/// on re-run). Stamps the plan-time source fingerprint (FIN-016) on first
/// creation: watermark + stream digest the verify step later checks.
pub async fn open_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    input: &NewMigrationOperation,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let env = envelope(
        OPEN_OPERATION,
        ctx.entity_id(),
        None,
        input.migration_key.clone(),
        serde_json::json!({
            "migration_key": input.migration_key,
            "batch_size": input.batch_size,
        }),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    let input = input.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (op, created) = operation::open(tx, inv.context.entity_id(), &input).await?;
            if created {
                let watermark = verify::current_watermark(tx).await?;
                let events = verify::source_stream(tx, watermark).await?;
                let d = digest::event_stream_digest(&events);
                tx.execute(rowutil::stmt(
                    "UPDATE migration_operations SET plan_source_digest = $2, \
                       source_high_water = $3 WHERE operation_id = $1::uuid",
                    vec![
                        op.operation_id.to_string().into(),
                        d.into(),
                        watermark.into(),
                    ],
                ))
                .await
                .map_err(MigrationError::storage)?;
            }
            let mut result = op_payload(&op);
            result["created"] = serde_json::json!(created);
            Ok(ok("OPENED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.expand` — additive book/calendar/profile expand + replay
/// principal provisioning. The catalog write (service principal +
/// membership) commits atomically with the tenant-side operation state.
pub async fn expand_operation(
    registry: &DbRegistry,
    catalog: &sea_orm::DatabaseConnection,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let env = envelope(
        EXPAND_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:expand"),
        serde_json::json!({"operation_id": operation_id.to_string()}),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    let catalog = catalog.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            // Idempotent re-entry: an op that already passed EXPANDED
            // (backfilling, verified, activated) has every expand step
            // recorded — a re-run is a no-op, not a state regression.
            // §7 ordering: expansion runs INSIDE the quiesced window —
            // QUIESCED is the entry state; PLANNED means the fence was
            // never engaged and expanding writable books is forbidden.
            if op.state != OperationState::Quiesced && op.state != OperationState::Expanded {
                if op.state == OperationState::Planned || op.state == OperationState::Preflighted {
                    return Err(MigrationError::forbidden(format!(
                        "operation_state:{}",
                        op.state.as_str()
                    ))
                    .into());
                }
                let mut result = op_payload(&op);
                result["already_expanded"] = serde_json::json!(true);
                return Ok(ok("EXPANDED", result));
            }
            let ex = expand::expand(tx, &op).await?;
            let pid = replay::ensure_replay_principal(
                &catalog,
                inv.context.tenant_id(),
                inv.context.entity_id(),
            )
            .await?;
            operation::transition(
                tx,
                op.operation_id,
                &[OperationState::Quiesced, OperationState::Expanded],
                OperationState::Expanded,
                "book_id = $4::uuid, replay_principal_id = $5::uuid,",
                vec![ex.book_id.to_string().into(), pid.to_string().into()],
            )
            .await?;
            // Seed batch 1 — the leased chain starts here (idempotent:
            // the epoch-scoped dedupe key makes a re-run a no-op).
            let job = jobs::queue::enqueue(
                tx,
                &inv.context.tenant_id(),
                &jobs::NewJob {
                    handler: digest::BACKFILL_JOB_HANDLER.to_string(),
                    handler_version: 1,
                    dedupe_key: digest::batch_job_dedupe_key(&op.operation_id, op.driver_epoch, 1),
                    input: serde_json::json!({
                        "operation_id": op.operation_id.to_string(),
                        "batch_seq": 1,
                    }),
                    entity_id: op.entity_id,
                    book_id: op.book_id,
                    command_id: Some(inv.command_id),
                    effect_id: None,
                    due_at: None,
                    max_attempts: 3,
                    correlation_id: inv.context.correlation_id().map(|s| s.to_string()),
                    causation_id: Some(inv.command_id.to_string()),
                },
            )
            .await
            .map_err(MigrationError::from)?;
            let mut result = op_payload(&op);
            result["book_id"] = serde_json::json!(ex.book_id.to_string());
            result["first_job_id"] = serde_json::json!(job.job_id.to_string());
            Ok(ok("EXPANDED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.verify` — parity computation + P09 evidence + PASS/FAIL.
/// Runs under the operator ctx (verify only READS projections); a FAIL
/// moves the operation to FAILED (resume via `migration.resume` after
/// forward-repair).
pub async fn verify_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let env = envelope(
        VERIFY_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:verify:{}", uuid::Uuid::new_v4()),
        serde_json::json!({"operation_id": operation_id.to_string()}),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            match op.state {
                OperationState::Backfilled | OperationState::Verified | OperationState::Failed => {}
                other => {
                    return Err(MigrationError::forbidden(format!(
                        "operation_state:{}",
                        other.as_str()
                    ))
                    .into())
                }
            }
            let outcome = verify::verify(tx, &inv, &op).await?;
            let to = if outcome.passed {
                OperationState::Verified
            } else {
                OperationState::Failed
            };
            tx.execute(rowutil::stmt(
                "UPDATE migration_operations SET state = $2, \
                   latest_parity_state = $3, version = version + 1, \
                   updated_at = NOW() \
                 WHERE operation_id = $1::uuid",
                vec![
                    op.operation_id.to_string().into(),
                    to.as_str().into(),
                    outcome.report.state.clone().into(),
                ],
            ))
            .await
            .map_err(MigrationError::storage)?;
            if outcome.passed {
                // The per-tenant capability checkpoint: VERIFIED is the
                // state activation's profile guard requires (§18.1.6).
                tx.execute(rowutil::stmt(
                    "UPDATE legal_entity_profile SET migration_state = 'VERIFIED', \
                       version = version + 1 \
                     WHERE entity_id = $1::uuid AND migration_state = 'EXPANDED'",
                    vec![op.entity_id.to_string().into()],
                ))
                .await
                .map_err(MigrationError::storage)?;
            } else {
                operation::mark_failed(tx, op.operation_id, "PARITY_FAIL", "parity").await?;
            }
            let mut result = op_payload(&op);
            result["state"] = serde_json::json!(to.as_str());
            result["report_id"] = serde_json::json!(outcome.report.report_id.to_string());
            result["parity"] = serde_json::json!(outcome.report.state);
            Ok(ok("VERIFIED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.activate` — approval-bound capability flip. `approval_id`
/// must carry a P10 approval whose intent digest binds this operation.
pub async fn activate_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
    approval_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let approval_id = *approval_id;
    let env = envelope(
        ACTIVATE_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:activate"),
        serde_json::json!({
            "operation_id": operation_id.to_string(),
            "approval_id": approval_id.to_string(),
        }),
        ctx.correlation_id().map(|s| s.to_string()),
        Some(approval_id),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            let verdict = activate::activate(tx, &inv, &op).await?;
            let mut result = op_payload(&op);
            match verdict {
                activate::ActivateVerdict::Activated => {
                    result["state"] = serde_json::json!("ACTIVATED");
                    Ok(ok("ACTIVATED", result))
                }
                // The stale-denial commits: the durable FAILED row is the
                // point — rolling it back would leave a stale approval
                // quietly retryable (§7 "changed input invalidates
                // approval" must be fail-closed).
                activate::ActivateVerdict::ApprovalStale => {
                    result["state"] = serde_json::json!("FAILED");
                    result["failure_code"] = serde_json::json!("APPROVAL_STALE");
                    Ok(ok("APPROVAL_STALE", result))
                }
            }
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.rollback` — §18.4 capability disable: profile → MAPPED,
/// pending batch jobs cancelled, additive tables untouched. The result
/// carries the cancelled-job count.
pub async fn rollback_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let env = envelope(
        ROLLBACK_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:rollback"),
        serde_json::json!({"operation_id": operation_id.to_string()}),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            let cancelled = activate::rollback(tx, &inv, &op).await?;
            let mut result = op_payload(&op);
            result["state"] = serde_json::json!("ROLLED_BACK");
            result["cancelled_jobs"] = serde_json::json!(cancelled);
            Ok(ok("ROLLED_BACK", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.resume` — restore `resume_state`, bump `driver_epoch`
/// (fresh dedupe namespace), re-seed the batch chain from
/// `batches_completed + 1`.
pub async fn resume_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let env = envelope(
        RESUME_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:resume:{}", uuid::Uuid::new_v4()),
        serde_json::json!({"operation_id": operation_id.to_string()}),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            let job_id = activate::resume(tx, &inv, &op).await?;
            let mut result = op_payload(&op);
            result["resumed_job_id"] = serde_json::json!(job_id.to_string());
            Ok(ok("RESUMED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

// ---------------------------------------------------------------------------
// Driver — claim → command → fenced finalize.
// ---------------------------------------------------------------------------

/// One pass over the migration lane: claim `migration.backfill.batch`
/// jobs (handler-scoped), run each through `uow::execute` (a real command
/// with a receipt), then finalize fenced. Per-job failures are captured
/// on the `BatchRun` so one poisoned op never wedges the lane.
pub async fn run_backfill_once(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    spec: &ClaimSpec,
) -> Result<Vec<BatchRun>, MigrationError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let tenant_id = ctx.tenant_id();
    let claimed = {
        let spec = spec.clone();
        let t = target.clone();
        routing::with_tenant_connection(registry, t, move |tx| {
            Box::pin(async move { claim_scoped(tx, &spec).await })
        })
        .await?
    };

    let mut runs = Vec::with_capacity(claimed.len());
    for job in claimed {
        let lease = job.lease(spec.lease_ms);
        match drive_one(registry, &target, &tenant_id, &job, &lease).await {
            Ok(mut run) => {
                run.job_id = job.job_id;
                runs.push(run);
            }
            Err(e) => runs.push(BatchRun {
                job_id: job.job_id,
                succeeded: false,
                outcome_json: None,
                error: Some(e.into()),
            }),
        }
    }
    Ok(runs)
}

async fn drive_one(
    registry: &DbRegistry,
    target: &Target,
    tenant_id: &Uuid,
    job: &JobRow,
    lease: &Lease,
) -> Result<BatchRun, MigrationError> {
    let op_id = job
        .input
        .get("operation_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| MigrationError::dependency("operation_id_missing"))?;

    // Read the op row in a short tx — the operation committed before the
    // job was enqueued, so it always resolves.
    let t = target.clone();
    let op = routing::with_tenant_connection(registry, t, move |tx| {
        Box::pin(async move {
            operation::get(tx, op_id).await.and_then(|o| {
                o.ok_or_else(|| MigrationError::not_found("migration_operation", op_id))
            })
        })
    })
    .await?;

    // The replay context — projection-only permission set (§18.2).
    let replay_ctx = replay::resolve_replay_context(registry, *tenant_id, &op)
        .await?
        .inner;

    let seq = job
        .input
        .get("batch_seq")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| MigrationError::dependency("batch_seq_missing"))?;

    let env = CommandEnvelope {
        command_type: BACKFILL_OPERATION.to_string(),
        contract_version: CONTRACT_VERSION,
        // Epoch-free key: a re-claimed batch under a NEW driver epoch
        // replays the same receipt rather than writing a second journal.
        idempotency_key: digest::batch_command_key(&op.operation_id, seq),
        entity_id: op.entity_id,
        book_id: op.book_id,
        target: Some(CommandTarget {
            resource_kind: "migration_operation".to_string(),
            resource_id: op.operation_id.to_string(),
            expected_version: None,
        }),
        payload: job.input.clone(),
        // Identity input stays epoch-free + job-free: whichever job lands
        // the batch first commits the receipt; later claimants replay it.
        source_refs: vec![SourceRef {
            kind: "migration_operations".to_string(),
            id: op.operation_id.to_string(),
            version: None,
        }],
        correlation_id: job.correlation_id.clone(),
        causation_id: job.causation_id.clone(),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };

    let outcome = uow::execute(registry, &replay_ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outcome = backfill::run_batch(tx, &inv).await?;
            Ok(ok(
                "BATCH_COMMITTED",
                serde_json::json!({
                    "batch_seq": outcome.batch_seq,
                    "scanned": outcome.scanned,
                    "mapped": outcome.mapped,
                    "accounted": outcome.accounted,
                    "needs_review": outcome.needs_review,
                    "unsupported": outcome.unsupported,
                    "drained": outcome.drained,
                    "next_job_id": outcome.next_job_id.map(|j| j.to_string()),
                }),
            ))
        })
    })
    .await;

    match outcome {
        Ok(execution) => {
            finalize(registry, target, job, lease, Ok(())).await?;
            let receipt = match &execution {
                Execution::Committed { receipt, .. } => receipt,
                Execution::Replay { receipt, .. } => receipt,
            };
            Ok(BatchRun {
                job_id: job.job_id,
                succeeded: true,
                outcome_json: Some(serde_json::json!({
                    "command_id": receipt.command_id.to_string(),
                    "batch_seq": seq,
                })),
                error: None,
            })
        }
        Err(e) => {
            let failure = Failure {
                class: if e.code() == vocab::RETRYABLE_CONFLICT {
                    FailureClass::Retryable
                } else {
                    FailureClass::Permanent
                },
                code: e.code().to_string(),
                reason: e.reason().to_string(),
            };
            finalize(registry, target, job, lease, Err(failure)).await?;
            Err(MigrationError::from(e))
        }
    }
}

/// Fenced finalize — `complete` on success, `fail` on a classified
/// handler error; a lost lease is a no-op (the reclaimer's finalize wins).
async fn finalize(
    registry: &DbRegistry,
    target: &Target,
    job: &JobRow,
    lease: &Lease,
    result: Result<(), Failure>,
) -> Result<(), MigrationError> {
    let job_id = job.job_id;
    let lease = lease.clone();
    let t = target.clone();
    routing::with_tenant_connection(registry, t, move |tx| {
        Box::pin(async move {
            let out = match result {
                Ok(()) => {
                    jobs::queue::complete(tx, job_id, &lease, serde_json::json!({"ok": true})).await
                }
                Err(f) => jobs::queue::fail(tx, job_id, &lease, &f).await,
            };
            out.map_err(MigrationError::from)
        })
    })
    .await
    .map(|_| ())
}

/// `queue::claim` restricted to the migration handler — identical lease
/// mechanics (FOR UPDATE SKIP LOCKED, fencing bump, inflight budget) plus
/// `AND handler = $4` so migration batches never steal another queue's
/// rows or vice versa.
async fn claim_scoped(
    tx: &DatabaseTransaction,
    spec: &ClaimSpec,
) -> Result<Vec<JobRow>, jobs::JobsError> {
    // Same bounds as `queue::claim` (re-declared: check_claim is
    // crate-private to the jobs module).
    if spec.worker.is_empty() || spec.worker.len() > jobs::types::MAX_OWNER_LEN {
        return Err(jobs::JobsError::forbidden("worker_bounds"));
    }
    if !(1..=jobs::types::MAX_CLAIM_BATCH).contains(&spec.limit) {
        return Err(jobs::JobsError::forbidden("claim_limit_bounds"));
    }
    if !(0..=jobs::types::MAX_LEASE_MS).contains(&spec.lease_ms) {
        return Err(jobs::JobsError::forbidden("lease_bounds"));
    }
    if spec.max_inflight < 1 || spec.max_inflight > jobs::types::MAX_CLAIM_BATCH {
        return Err(jobs::JobsError::forbidden("max_inflight_bounds"));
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
               WHERE handler = $4 \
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
                digest::BACKFILL_JOB_HANDLER.into(),
            ],
        ))
        .await
        .map_err(jobs::JobsError::storage)?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let raw: String = row
            .try_get("", "job_id")
            .map_err(jobs::JobsError::storage)?;
        let id = Uuid::parse_str(&raw).map_err(|_| jobs::JobsError::dependency("job_id_decode"))?;
        out.push(
            jobs::queue::get(tx, id)
                .await?
                .ok_or_else(|| jobs::JobsError::dependency("claimed_job_vanished"))?,
        );
    }
    Ok(out)
}

async fn live_leases(tx: &DatabaseTransaction) -> Result<i64, jobs::JobsError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT COUNT(*)::text AS n FROM jobs \
             WHERE state = 'LEASED' AND lease_expiry > NOW() AND handler <> $1",
            vec![jobs::queue::AGENT_RUN_HANDLER.into()],
        ))
        .await
        .map_err(jobs::JobsError::storage)?
        .ok_or_else(|| jobs::JobsError::dependency("inflight_count"))?;
    let n: String = row.try_get("", "n").map_err(jobs::JobsError::storage)?;
    n.parse()
        .map_err(|_| jobs::JobsError::dependency("inflight_count_decode"))
}

// ---------------------------------------------------------------------------
// §7 cutover commands — backup → rehearse → preflight → quiesce →
// external scan → approve → postcheck → status.
// ---------------------------------------------------------------------------

/// `migration.backup` — record the coherent recovery-set manifest for the
/// operation's entity (§7.1). Secrets-free: the catalog facts carry only
/// presence flags, never the DSN. Idempotent per open op — re-runs mint a
/// new set (`seq` advances; earlier sets stay for audit).
pub async fn backup_operation(
    registry: &DbRegistry,
    catalog: &sea_orm::DatabaseConnection,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let env = envelope(
        BACKUP_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:backup:{}", uuid::Uuid::new_v4()),
        serde_json::json!({"operation_id": operation_id.to_string()}),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    let catalog = catalog.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            if !op.state.is_pre_activation() && op.state != OperationState::Failed {
                return Err(MigrationError::forbidden(format!(
                    "operation_state:{}",
                    op.state.as_str()
                ))
                .into());
            }
            let facts = recovery::catalog_facts(&catalog, inv.context.tenant_id()).await?;
            let outcome = recovery::record_set(tx, &op, inv.command_id, &facts).await?;
            let mut result = op_payload(&op);
            result["set_id"] = serde_json::json!(outcome.set_id.to_string());
            result["set_state"] = serde_json::json!(outcome.state);
            Ok(ok("BACKED_UP", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.rehearse_restore` — copy the manifest's PK sample into a
/// scratch schema, re-read, re-fingerprint, drop (§7: rehearse
/// restoration, not just backup creation).
pub async fn rehearse_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
    set_id: Option<&Uuid>,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let set_id = set_id.copied();
    let env = envelope(
        REHEARSE_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:rehearse:{}", uuid::Uuid::new_v4()),
        serde_json::json!({
            "operation_id": operation_id.to_string(),
            "set_id": set_id.map(|s| s.to_string()),
        }),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, _inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            if !op.state.is_pre_activation() && op.state != OperationState::Failed {
                return Err(MigrationError::forbidden(format!(
                    "operation_state:{}",
                    op.state.as_str()
                ))
                .into());
            }
            let set = match set_id {
                Some(id) => recovery::get_set(tx, id)
                    .await?
                    .ok_or_else(|| MigrationError::not_found("migration_recovery_set", id))?,
                None => recovery::latest_set(tx, operation_id)
                    .await?
                    .ok_or_else(|| {
                        MigrationError::not_found("migration_recovery_set", operation_id)
                    })?,
            };
            let (passed, detail) = recovery::rehearse(tx, &op, &set).await?;
            recovery::record_rehearsal(tx, &set, passed, None).await?;
            let mut result = op_payload(&op);
            result["set_id"] = serde_json::json!(set.set_id.to_string());
            result["rehearsal_passed"] = serde_json::json!(passed);
            result["rehearsal"] = detail;
            Ok(ok("REHEARSED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.preflight` — the §7.1 admission battery + dry-run diff.
/// `accept_review=true` is the operator's explicit acknowledgement of
/// NEEDS_REVIEW findings; BLOCKED always fails the op (durable checkpoint).
pub async fn preflight_operation(
    registry: &DbRegistry,
    catalog: &sea_orm::DatabaseConnection,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
    accept_review: bool,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let env = envelope(
        PREFLIGHT_OPERATION,
        ctx.entity_id(),
        None,
        format!(
            "migration:{operation_id}:preflight:{}",
            uuid::Uuid::new_v4()
        ),
        serde_json::json!({
            "operation_id": operation_id.to_string(),
            "accept_review": accept_review,
        }),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    let catalog = catalog.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            if op.state != OperationState::Planned && op.state != OperationState::Preflighted {
                return Err(MigrationError::forbidden(format!(
                    "operation_state:{}",
                    op.state.as_str()
                ))
                .into());
            }
            let facts = recovery::catalog_facts(&catalog, inv.context.tenant_id()).await?;
            let outcome = preflight::run(tx, &inv, &op, &facts, accept_review).await?;
            let mut result = op_payload(&op);
            result["report_id"] = serde_json::json!(outcome.report.report_id.to_string());
            result["preflight_state"] = serde_json::json!(outcome.state);
            Ok(ok("PREFLIGHTED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.quiesce` — engage the DB write fence for the entity and
/// durably checkpoint live queue work (§7.2). Idempotent per op — a
/// replayed command returns the same receipt.
pub async fn quiesce_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let env = envelope(
        QUIESCE_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:quiesce"),
        serde_json::json!({"operation_id": operation_id.to_string()}),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            // The fence DDL lives on tenants provisioned before HC08 —
            // installing it here makes the quiesce self-sufficient.
            fence::install(tx).await?;
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            if op.state != OperationState::Preflighted {
                return Err(MigrationError::forbidden(format!(
                    "operation_state:{}",
                    op.state.as_str()
                ))
                .into());
            }
            let outcome = fence::engage(tx, &op, inv.command_id).await?;
            // Drain/checkpoint accepted work before the fence is reported —
            // QUEUED rows are durably named, LEASED rows get cancel_requested
            // (§7.2). All inside the same transaction as the fence flip.
            let (queued, leased) = fence::checkpoint_live_work(tx, &op, &outcome).await?;
            operation::transition(
                tx,
                op.operation_id,
                &[OperationState::Preflighted],
                OperationState::Quiesced,
                "",
                vec![],
            )
            .await?;
            operation::record_step(tx, op.operation_id, "quiesced").await?;
            let mut result = op_payload(&op);
            result["state"] = serde_json::json!("QUIESCED");
            result["fence_epoch"] = serde_json::json!(outcome.fence_epoch);
            result["watermarks"] = outcome.watermarks;
            result["checkpointed"] = serde_json::json!({"queued": queued, "leased": leased});
            Ok(ok("QUIESCED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.external_scan` — durable report over parked provider
/// effects + the quarantined inbox (§7.3). Never re-sends.
pub async fn external_scan_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let env = envelope(
        EXTERNAL_SCAN_OPERATION,
        ctx.entity_id(),
        None,
        format!(
            "migration:{operation_id}:external_scan:{}",
            uuid::Uuid::new_v4()
        ),
        serde_json::json!({"operation_id": operation_id.to_string()}),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            let outcome = external::run(tx, &inv, &op).await?;
            let mut result = op_payload(&op);
            result["report_id"] = serde_json::json!(outcome.report.report_id.to_string());
            result["scan_state"] = serde_json::json!(outcome.report.state);
            Ok(ok("SCANNED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.approve` — governed consent bound to the live cutover
/// coordinates (§7.6). The workflow approval must exist in the payload's
/// `approval_id`; `migration.activate` re-validates the binding.
pub async fn approve_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
    approval_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let approval_id = *approval_id;
    let env = envelope(
        APPROVE_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:approve"),
        serde_json::json!({
            "operation_id": operation_id.to_string(),
            "approval_id": approval_id.to_string(),
        }),
        ctx.correlation_id().map(|s| s.to_string()),
        Some(approval_id),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            let outcome = approve::approve(tx, &inv, &op, approval_id).await?;
            let mut result = op_payload(&op);
            result["state"] = serde_json::json!("APPROVED_FOR_CUTOVER");
            result["approval_row_id"] =
                serde_json::json!(outcome.approval_row.approval_row_id.to_string());
            Ok(ok("APPROVED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.postcheck` — the §7.8 post-activation battery. Savepoint
/// probes make the negative tests real without leaving a footprint.
pub async fn postcheck_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
) -> Result<Execution, MigrationError> {
    require_operator(ctx)?;
    let operation_id = *operation_id;
    let env = envelope(
        POSTCHECK_OPERATION,
        ctx.entity_id(),
        None,
        format!(
            "migration:{operation_id}:postcheck:{}",
            uuid::Uuid::new_v4()
        ),
        serde_json::json!({"operation_id": operation_id.to_string()}),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let op = operation::get_for_update(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            if op.state != OperationState::Activated {
                return Err(MigrationError::forbidden(format!(
                    "operation_state:{}",
                    op.state.as_str()
                ))
                .into());
            }
            let outcome = postcheck::run(tx, &inv, &op).await?;
            let mut result = op_payload(&op);
            result["report_id"] = serde_json::json!(outcome.report.report_id.to_string());
            result["postcheck_state"] = serde_json::json!(outcome.report.state);
            Ok(ok("POSTCHECKED", result))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// `migration.status` — member-visible inspection. No operator gate:
/// owners may inspect authorized status; the payload is secrets-free.
pub async fn status_operation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation_id: &Uuid,
) -> Result<Execution, MigrationError> {
    let operation_id = *operation_id;
    let env = envelope(
        STATUS_OPERATION,
        ctx.entity_id(),
        None,
        format!("migration:{operation_id}:status:{}", uuid::Uuid::new_v4()),
        serde_json::json!({"operation_id": operation_id.to_string()}),
        ctx.correlation_id().map(|s| s.to_string()),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, _inv| {
        Box::pin(async move {
            let op = operation::get(tx, operation_id)
                .await?
                .ok_or_else(|| MigrationError::not_found("migration_operation", operation_id))?;
            let snapshot = status::snapshot(tx, &op).await?;
            Ok(ok("REPORTED", snapshot))
        })
    })
    .await
    .map_err(MigrationError::from)
}

/// Read-side helper (no command envelope): list ops for the status page.
pub async fn list_operations(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    entity_id: Option<Uuid>,
) -> Result<Vec<serde_json::Value>, MigrationError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move { status::list_ops(tx, entity_id).await })
    })
    .await
}
