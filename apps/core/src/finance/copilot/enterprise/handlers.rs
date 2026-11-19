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
//!   * [`EvalRunHandler`] (`agent.eval.run` v1) — drives one queued eval
//!     run through the injected `ModelAdapter` inside its declared cost
//!     envelope.
//!
//! Failure taxonomy mirrors P08: `FORBIDDEN`/`FEATURE_UNAVAILABLE`/
//! `RESOURCE_NOT_FOUND`/`IDEMPOTENCY_CONFLICT`/`APPROVAL_REQUIRED`/
//! `APPROVAL_STALE` are `Permanent` (they can never succeed by retry);
//! `RETRYABLE_CONFLICT`/`DEPENDENCY_UNAVAILABLE`/`VERSION_CONFLICT` are
//! `Retryable` (bounded attempts + backoff); `PERMANENT` maps verbatim.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use sea_orm::DatabaseTransaction;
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

/// Drives one queued eval run inside its cost/token/case envelope.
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

        let run = evals::run_eval(tx, self.adapter.as_ref(), &run_id)
            .await
            .map_err(|e| failure_for(&e))?;

        Ok(json!({
            "run_id": run_id.to_string(),
            "state": run.state.as_str(),
            "cases_scored": run.cases_scored,
            "cases_passed": run.cases_passed,
            "cost_micros": run.cost_micros,
            "tokens": run.tokens,
        }))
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
