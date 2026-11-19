//! The lane's `JobHandler`s — what `run_jobs_once` dispatches for the
//! durable surfaces.
//!
//!   * [`AutomationRunHandler`] (`agent.automation.run` v1) — executes
//!     ONE scheduled emission inside the job's transaction: re-loads the
//!     definition (the emitted input is a claim, not authority), refuses
//!     unless ACTIVE/EXHAUSTED, re-runs the profile gate, re-resolves
//!     the pinned service-principal (FIN-008 — authority re-checks every
//!     run), and invokes the constrained tool through `enterprise::invoke`
//!     — the same contract + preview path humans use. The handler
//!     never writes a ledger table: the tool contract decides whether
//!     the emission is an `Answer` (read) or a P10 action `Preview`
//!     (artifact awaiting bound human approval).
//!   * [`EvalRunHandler`] (`agent.eval.run` v1) — drives one lease-bounded
//!     slice of a queued eval run through the injected `ModelAdapter`
//!     inside its declared cost envelope, and lands the run FAILED rather
//!     than leaving it QUEUED or RUNNING when the slice cannot succeed.
//!
//! Failure taxonomy mirrors P08: `FORBIDDEN`/`FEATURE_UNAVAILABLE`/
//! `RESOURCE_NOT_FOUND`/`IDEMPOTENCY_CONFLICT`/`APPROVAL_REQUIRED`/
//! `APPROVAL_STALE` are `Permanent` (they can never succeed by retry);
//! `RETRYABLE_CONFLICT`/`DEPENDENCY_UNAVAILABLE`/`VERSION_CONFLICT` are
//! `Retryable` (bounded attempts + backoff); `PERMANENT` maps verbatim.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{resolve_worker, RequestSelection};
use crate::finance::context::error as vocab;
use crate::finance::jobs::types::{Failure, FailureClass, JobRow};
use crate::finance::jobs::worker::{JobHandler, Registry};

use super::error::EnterpriseError;
use super::evals::{self, ModelAdapter};
use super::profiles;
use super::schedules;
use super::types::*;

// ---------------------------------------------------------------------------
// Failure mapping
// ---------------------------------------------------------------------------

fn failure_for(e: &EnterpriseError) -> Failure {
    let class = match e.code() {
        c if c == vocab::RETRYABLE_CONFLICT
            || c == vocab::DEPENDENCY_UNAVAILABLE
            || c == vocab::VERSION_CONFLICT =>
        {
            FailureClass::Retryable
        }
        _ => FailureClass::Permanent,
    };
    Failure {
        class,
        code: e.code().to_string(),
        reason: e.reason().to_string(),
    }
}

// ---------------------------------------------------------------------------
// agent.automation.run
// ---------------------------------------------------------------------------

/// Emits one scheduled automation run — a constrained tool invocation
/// under the automation's bound profile + service principal.
pub struct AutomationRunHandler {
    pub registry: Arc<DbRegistry>,
}

impl JobHandler for AutomationRunHandler {
    fn handle<'c>(
        &'c self,
        tx: &'c DatabaseTransaction,
        job: &'c JobRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>> {
        Box::pin(async move { self.execute(tx, job).await })
    }
}

impl AutomationRunHandler {
    async fn execute(
        &self,
        tx: &DatabaseTransaction,
        job: &JobRow,
    ) -> Result<serde_json::Value, Failure> {
        let automation_id = job
            .input
            .get("automation_id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| Failure {
                class: FailureClass::Permanent,
                code: vocab::FORBIDDEN.to_string(),
                reason: "job_input_invalid:automation_id".to_string(),
            })?;

        // Authority comes from the row, not the claim.
        let row = schedules::load_for_job(tx, &automation_id)
            .await
            .map_err(|e| failure_for(&e))?
            .ok_or_else(|| Failure {
                class: FailureClass::Permanent,
                code: vocab::RESOURCE_NOT_FOUND.to_string(),
                reason: format!("agent_automations:{automation_id}"),
            })?;

        // A definition that left the schedulable states between dispatch
        // and delivery is skipped — suspension/cancellation already
        // landed; completing the job records the skip in the journal.
        match row.state {
            AutomationState::Active | AutomationState::Exhausted => {}
            AutomationState::Cancelled => return Ok(json!({"skipped": "automation_cancelled"})),
            other => {
                return Ok(json!({"skipped": "automation_not_active", "state": other.as_str()}))
            }
        }
        if row.cancel_requested {
            return Ok(json!({"skipped": "automation_cancel_requested"}));
        }
        // An agent run is queued as `agent.run`, never as this handler's job;
        // a row of that kind reaching here has nothing for this handler to do.
        if row.action_kind == ActionKind::AgentRun {
            return Ok(json!({"skipped": "action_agent_run"}));
        }
        if row.action_kind == ActionKind::None {
            return Ok(json!({"skipped": "action_inert"}));
        }

        // The profile gate re-runs at execution — the stored action is
        // only as safe as the *current* profile definition.
        let profile = profiles::profile(&row.profile_id).ok_or_else(|| Failure {
            class: FailureClass::Permanent,
            code: vocab::FEATURE_UNAVAILABLE.to_string(),
            reason: format!("unknown_profile:{}", row.profile_id),
        })?;
        schedules::validate_action(profile, row.schedule_kind, row.action_kind, &row.action)
            .map_err(|e| failure_for(&e))?;

        // Resolve the pinned service principal — membership re-verified
        // every run; a revoked SP dead-letters the job with AUTH_DENIED.
        let selection = RequestSelection {
            entity_id: Some(row.entity_id),
            book_id: row.book_id,
            correlation_id: Some(format!("agent-automation:{}", row.automation_id)),
            causation_id: job.causation_id.clone(),
        };
        let worker_principal_id = row.worker_principal_id.ok_or_else(|| Failure {
            class: FailureClass::Permanent,
            code: vocab::FORBIDDEN.to_string(),
            reason: "job_input_invalid:worker_principal_id".to_string(),
        })?;
        let ctx = resolve_worker(
            self.registry.as_ref(),
            worker_principal_id,
            row.tenant_id,
            &selection,
        )
        .await
        .map_err(|e| {
            let wrapped = EnterpriseError::from(e);
            failure_for(&wrapped)
        })?;

        // The constrained invocation — the profile gate + the contract
        // gate both re-run inside `invoke`.
        let tool_id = row
            .action
            .get("tool_id")
            .and_then(|t| t.as_str())
            .ok_or_else(|| Failure {
                class: FailureClass::Permanent,
                code: vocab::FORBIDDEN.to_string(),
                reason: "job_input_invalid:action_tool_id".to_string(),
            })?;
        let args = row.action.get("args").cloned().unwrap_or_else(|| json!({}));

        let outcome = super::invoke(
            self.registry.as_ref(),
            &ctx,
            &row.profile_id,
            row.action_kind.mode(),
            tool_id,
            &args,
        )
        .await
        .map_err(|e| failure_for(&e))?;

        // Bound the journal artifact — previews name their artifact id;
        // reads name their fact-count. Never the full payload.
        let result = match &outcome {
            super::super::sme::ToolOutcome::Answer(a) => json!({
                "tool_id": tool_id,
                "outcome": "answer",
                "facts": a.facts.len(),
            }),
            super::super::sme::ToolOutcome::Preview(p) => json!({
                "tool_id": tool_id,
                "outcome": "preview",
                "preview_id": p.preview_id.to_string(),
            }),
            super::super::sme::ToolOutcome::Unavailable { reference, reason } => json!({
                "tool_id": tool_id,
                "outcome": "unavailable",
                "reference": reference,
                "reason": reason,
            }),
        };
        Ok(truncate_result(result))
    }
}

// ---------------------------------------------------------------------------
// agent.eval.run
// ---------------------------------------------------------------------------

/// Drives one slice of a queued eval run inside its cost/token/case
/// envelope.
///
/// The slice runs under `SAVEPOINT eval_slice`. When it fails with a
/// permanent error (a missing dataset, denied provenance) or with any error
/// on the job's last attempt, the slice's writes are rolled back to the
/// savepoint, the run is written FAILED with the error's reason in the same
/// transaction, and the job completes: a run row is never left QUEUED or
/// RUNNING behind a dead-lettered job. Only a retryable error with attempts
/// left fails the job, so it retries.
pub struct EvalRunHandler {
    pub adapter: Arc<dyn ModelAdapter>,
}

impl JobHandler for EvalRunHandler {
    fn handle<'c>(
        &'c self,
        tx: &'c DatabaseTransaction,
        job: &'c JobRow,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>> {
        Box::pin(async move { self.execute(tx, job).await })
    }
}

/// The job's `tenant_id`: absent on a job queued before the input carried
/// it, refused when present and malformed.
fn job_tenant(job: &JobRow) -> Result<Option<Uuid>, EnterpriseError> {
    match job.input.get("tenant_id") {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(v) => v
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .map(Some)
            .ok_or_else(|| EnterpriseError::forbidden("job_input_invalid:tenant_id")),
    }
}

/// Whether a failed attempt is the job's last (`attempts` counts only the
/// earlier failures).
fn is_final_attempt(job: &JobRow) -> bool {
    job.attempts.saturating_add(1) >= job.max_attempts
}

fn eval_result(run: &EvalRunRow, continuation: Option<Uuid>) -> serde_json::Value {
    let mut out = json!({
        "run_id": run.run_id.to_string(),
        "state": run.state.as_str(),
        "cases_scored": run.cases_scored,
        "cases_passed": run.cases_passed,
        "cost_micros": run.cost_micros,
        "tokens": run.tokens,
    });
    if let Some(reason) = run.summary.get("reason").and_then(|r| r.as_str()) {
        out["reason"] = json!(reason);
    }
    if let Some(job_id) = continuation {
        out["continuation_job_id"] = json!(job_id.to_string());
    }
    truncate_result(out)
}

async fn savepoint(tx: &DatabaseTransaction, sql: &str) -> Result<(), Failure> {
    tx.execute_unprepared(sql)
        .await
        .map(|_| ())
        .map_err(|e| failure_for(&EnterpriseError::storage(e)))
}

impl EvalRunHandler {
    async fn execute(
        &self,
        tx: &DatabaseTransaction,
        job: &JobRow,
    ) -> Result<serde_json::Value, Failure> {
        let run_id = job
            .input
            .get("run_id")
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or_else(|| Failure {
                class: FailureClass::Permanent,
                code: vocab::FORBIDDEN.to_string(),
                reason: "job_input_invalid:run_id".to_string(),
            })?;

        savepoint(tx, "SAVEPOINT eval_slice").await?;
        let slice = match job_tenant(job) {
            Ok(tenant_id) => {
                evals::run_eval(tx, self.adapter.as_ref(), job, &run_id, tenant_id).await
            }
            Err(e) => Err(e),
        };
        let err = match slice {
            Ok(out) => {
                savepoint(tx, "RELEASE SAVEPOINT eval_slice").await?;
                return Ok(eval_result(&out.run, out.continuation));
            }
            Err(e) => e,
        };
        let failure = failure_for(&err);
        if failure.class == FailureClass::Retryable && !is_final_attempt(job) {
            return Err(failure);
        }
        savepoint(tx, "ROLLBACK TO SAVEPOINT eval_slice").await?;
        savepoint(tx, "RELEASE SAVEPOINT eval_slice").await?;
        match evals::fail_run(tx, &run_id, err.reason()).await {
            Ok(Some(run)) => Ok(eval_result(&run, None)),
            // No run row to leave stuck: the job dead-letters as before.
            Ok(None) => Err(failure),
            Err(e) => Err(failure_for(&e)),
        }
    }
}

// ---------------------------------------------------------------------------
// Registration
// ---------------------------------------------------------------------------

/// Register the lane's handlers on a worker registry — the typed
/// surface `run_jobs_once` dispatches (`agent.automation.run` +
/// `agent.eval.run`, both v1).
pub fn register_handlers(
    registry: &mut Registry,
    db: Arc<DbRegistry>,
    eval_adapter: Arc<dyn ModelAdapter>,
) {
    registry.register(
        handler::AUTOMATION_RUN,
        handler::VERSION_V1,
        Arc::new(AutomationRunHandler { registry: db }),
    );
    registry.register(
        handler::EVAL_RUN,
        handler::VERSION_V1,
        Arc::new(EvalRunHandler {
            adapter: eval_adapter,
        }),
    );
}

/// Bounded serialized result — the journal row stays small.
fn truncate_result(v: serde_json::Value) -> serde_json::Value {
    let s = v.to_string();
    if s.len() <= MAX_JOB_RESULT_BYTES {
        v
    } else {
        json!({"truncated": true})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::jobs::types::JobState;

    fn job(attempts: i32, max_attempts: i32, input: serde_json::Value) -> JobRow {
        JobRow {
            job_id: Uuid::nil(),
            dedupe_key: "agent-eval:x".into(),
            handler: handler::EVAL_RUN.into(),
            handler_version: handler::VERSION_V1,
            input,
            input_digest: String::new(),
            entity_id: Uuid::nil(),
            book_id: None,
            command_id: None,
            effect_id: None,
            correlation_id: None,
            causation_id: None,
            due_at: None,
            state: JobState::Leased,
            attempts,
            max_attempts,
            lease_owner: None,
            lease_expiry: None,
            fencing: 1,
            cancel_requested: false,
            last_error_code: None,
            last_error_reason: None,
            result: None,
            completed_at: None,
        }
    }

    #[test]
    fn only_the_last_attempt_turns_a_retryable_error_into_failed() {
        assert!(!is_final_attempt(&job(0, 3, json!({}))));
        assert!(!is_final_attempt(&job(1, 3, json!({}))));
        assert!(is_final_attempt(&job(2, 3, json!({}))));
        assert!(is_final_attempt(&job(0, 1, json!({}))));
        // A dependency error is retryable, a refusal or missing row is not.
        assert_eq!(
            failure_for(&EnterpriseError::dependency("x")).class,
            FailureClass::Retryable
        );
        assert_eq!(
            failure_for(&EnterpriseError::retryable("eval_lease_lost")).class,
            FailureClass::Retryable
        );
        assert_eq!(
            failure_for(&EnterpriseError::forbidden("eval_provenance_denied:X")).class,
            FailureClass::Permanent
        );
        assert_eq!(
            failure_for(&EnterpriseError::not_found("agent_eval_datasets", "d")).class,
            FailureClass::Permanent
        );
    }

    #[test]
    fn the_tenant_comes_from_the_job_input() {
        let t = Uuid::from_u128(5);
        assert_eq!(
            job_tenant(&job(0, 3, json!({"tenant_id": t.to_string()}))).unwrap(),
            Some(t)
        );
        assert_eq!(
            job_tenant(&job(0, 3, json!({"run_id": "r"}))).unwrap(),
            None
        );
        assert_eq!(
            job_tenant(&job(0, 3, json!({"tenant_id": null}))).unwrap(),
            None
        );
        assert_eq!(
            job_tenant(&job(0, 3, json!({"tenant_id": "nope"})))
                .unwrap_err()
                .reason(),
            "job_input_invalid:tenant_id"
        );
    }
}
