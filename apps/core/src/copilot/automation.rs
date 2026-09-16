//! The `Automation_Runner` — safe asynchronous automation execution.
//!
//! Port of `finops_api.copilot.automation`: executes a definition's ordered
//! steps asynchronously and records exactly ONE terminal run
//! (`SUCCEEDED` | `FAILED` | `BLOCKED`):
//!
//! * `BLOCKED` when the action's required scope is absent — the gate denied
//!   before submission, so no command was forwarded and no ledger write
//!   occurred;
//! * `FAILED` when grounding or any step errors — no command submitted;
//! * `SUCCEEDED` otherwise, recording the submission's audit id as the run's
//!   action reference.

use std::sync::Arc;
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::copilot::command_gate;
use crate::copilot::engine::{CopilotEngine, CopilotFailure};
use crate::copilot::grounding::{
    build_grounding, GroundingContext, GroundingOptions,
};
use crate::copilot::models::*;
use crate::copilot::store;

/// A per-run step runner: receives the definition and the owning tenant's
/// grounding snapshot and produces the ordered step outputs. A runner that
/// errors models a failing step and drives the run FAILED.
pub type StepOutcome =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>;

type StepRunnerInner =
    Arc<dyn Fn(&AutomationDefinition, &GroundingContext) -> StepOutcome + Send + Sync>;

#[derive(Clone)]
pub struct StepRunner(StepRunnerInner);

impl StepRunner {
        pub fn new(
        f: impl Fn(&AutomationDefinition, &GroundingContext) -> StepOutcome + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(f))
    }

    /// The tolerant default: pass steps through unchanged (a well-formed
    /// definition with no failing step completes without error).
    pub fn passthrough() -> Self {
        Self::new(|_definition, _grounding| Box::pin(async { Ok(()) }))
    }
}

/// Executes definitions to terminal runs against one engine.
pub struct AutomationRunner {
    engine: Arc<CopilotEngine>,
    step_runner: StepRunner,
    grounding_options: Option<GroundingOptions>,
}

impl AutomationRunner {
    /// Runner over the engine with the tolerant default step runner.
    pub fn new(engine: Arc<CopilotEngine>) -> Self {
        Self {
            engine,
            step_runner: StepRunner::passthrough(),
            grounding_options: None,
        }
    }

    /// Inject a custom step runner (e.g. dsir-module-driven under a mock LM).
    pub fn with_step_runner(mut self, runner: StepRunner) -> Self {
        self.step_runner = runner;
        self
    }

    pub fn with_grounding_options(mut self, options: GroundingOptions) -> Self {
        self.grounding_options = Some(options);
        self
    }

    /// Create a RUNNING run and drive it to its terminal status.
    ///
    /// With `await_completion` the execution finishes before returning;
    /// otherwise it is scheduled on the tokio runtime and the run id returns
    /// immediately.
    pub async fn trigger(
        &self,
        ctx: &TenantContext,
        definition_id: Uuid,
        await_completion: bool,
    ) -> Result<Uuid, CopilotFailure> {
        // Definition read through the tenant-scoped store only.
        let definition =
            store::read_automation(self.engine.registry(), ctx, definition_id)
                .await
                .map_err(CopilotFailure::Store)?;
        let run = store::create_run(self.engine.registry(), ctx, definition_id)
            .await
            .map_err(CopilotFailure::Store)?;
        let run_id = run.id;

        if await_completion {
            execute_run(
                &self.engine,
                &self.step_runner,
                self.grounding_options.clone(),
                ctx,
                &definition,
                run_id,
            )
            .await?;
        } else {
            let engine = Arc::clone(&self.engine);
            let step_runner = self.step_runner.clone();
            let ctx = ctx.clone();
            tokio::spawn(async move {
                if let Err(err) = execute_run(
                    &engine,
                    &step_runner,
                    None,
                    &ctx,
                    &definition,
                    run_id,
                )
                .await
                {
                    tracing::error!(error = ?err, "background automation run failed");
                }
            });
        }
        Ok(run_id)
    }
}

/// Run the ordered steps then finalize with EXACTLY one terminal status.
async fn execute_run(
    engine: &CopilotEngine,
    step_runner: &StepRunner,
    options: Option<GroundingOptions>,
    ctx: &TenantContext,
    definition: &AutomationDefinition,
    run_id: Uuid,
) -> Result<AutomationRun, CopilotFailure> {
    // Phase 1 — grounding + steps; ANY error ⇒ FAILED, nothing submitted.
    let ran_steps = match build_grounding(engine.registry(), ctx, options).await {
        Ok(grounding) => (step_runner.0)(definition, &grounding)
            .await
            .map(|_| ()),
        Err(e) => Err(format!("grounding unavailable: {e}")),
    };
    if let Err(step_error) = ran_steps {
        return store::finalize_run(engine.registry(), ctx, run_id, RUN_STATUS_FAILED, None)
            .await
            .map_err(|_| CopilotFailure::Validation(step_error));
    }

    // Phase 2 — only a command-mapped action reaches the ledger, only via the
    // gate. No mapped action ⇒ SUCCEEDED with nothing submitted.
    let Some(action) = build_action(definition) else {
        return store::finalize_run(
            engine.registry(),
            ctx,
            run_id,
            RUN_STATUS_SUCCEEDED,
            None,
        )
        .await
        .map_err(CopilotFailure::Store);
    };

    match command_gate::submit(
        engine.registry(),
        ctx,
        action,
        CAPABILITY_AUTOMATION_STEP,
        None,
    )
    .await
    {
        Ok(result) => {
            if result.authorization_denied && !result.submitted {
                // Scope absent ⇒ BLOCKED; the gate already forwarded nothing.
                return store::finalize_run(
                    engine.registry(),
                    ctx,
                    run_id,
                    RUN_STATUS_BLOCKED,
                    None,
                )
                .await
                .map_err(CopilotFailure::Store);
            }
            let submitted_ref = result.audit_id.filter(|_| result.submitted);
            store::finalize_run(
                engine.registry(),
                ctx,
                run_id,
                RUN_STATUS_SUCCEEDED,
                submitted_ref,
            )
            .await
            .map_err(CopilotFailure::Store)
        }
        Err(gate_error) => {
            store::finalize_run(engine.registry(), ctx, run_id, RUN_STATUS_FAILED, None)
                .await
                .map_err(|_| CopilotFailure::Store(gate_error))
        }
    }
}

/// Build the command-mapped action from a definition's terminal action, if
/// any; payload amounts ride verbatim as Monetary_Strings.
fn build_action(definition: &AutomationDefinition) -> Option<ScopeGatedAction> {
    let name = definition.action.get("name")?.as_str()?.to_string();
    command_gate::required_scope(&name)?;

    let payload = definition
        .action
        .get("payload")
        .cloned()
        .filter(|p| p.is_object())
        .unwrap_or_else(|| serde_json::json!({}));

    let aggregate_id = definition
        .action
        .get("aggregate_id")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| {
            definition
                .id
                .map(|id| id.to_string())
                .unwrap_or_else(|| Uuid::new_v4().to_string())
        });
    let expected_version = definition
        .action
        .get("expected_version")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    Some(ScopeGatedAction {
        name,
        payload,
        aggregate_id,
        expected_version: i32::try_from(expected_version).unwrap_or(0),
    })
}
