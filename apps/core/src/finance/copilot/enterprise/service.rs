//! The command-surface for the enterprise agent lane — every mutation is
//! a journaled `uow::execute` command under `policy:manage`; every read
//! is a plain tenant-scoped query under `audit:read`. The dispatch sweep
//! (`dispatch_due`) is a worker function: routing-verified, not
//! capability-gated, like the P08 runner it feeds.

use std::future::Future;
use std::pin::Pin;

use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::routing;
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution};

use super::agent_triggers;
use super::error::EnterpriseError;
use super::evals;
use super::legacy;
use super::profiles::{self, AgentProfile};
use super::schedules;
use super::types::*;

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), EnterpriseError> {
    if !ctx.has_capability(cap) {
        return Err(EnterpriseError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: Value,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: CONTRACT_V1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn effect(kind: &str, key: String, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: None,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn automation_view(row: &AutomationRow) -> Value {
    json!({
        "automation_id": row.automation_id.to_string(),
        "name": row.name,
        "profile_id": row.profile_id,
        "worker_principal_id": row.worker_principal_id.map(|u| u.to_string()),
        "schedule_kind": row.schedule_kind.as_str(),
        "schedule": row.schedule,
        "action_kind": row.action_kind.as_str(),
        "action": row.action,
        "approval_mode": row.approval_mode.as_str(),
        "max_runs": row.max_runs,
        "runs_count": row.runs_count,
        "run_seq": row.run_seq,
        "state": row.state.as_str(),
        "mapping_status": row.mapping_status.as_str(),
        "source": row.source.as_str(),
        "import_report": row.import_report,
        "next_due_at": row.next_due_at.map(|t| t.to_rfc3339()),
        "last_job_id": row.last_job_id.map(|u| u.to_string()),
        "run_as_user_id": row.run_as_user_id.map(|u| u.to_string()),
        "runs_day": row.runs_day.map(|d| d.to_string()),
        "runs_today": row.runs_today,
        "row_version": row.row_version,
    })
}

fn dataset_view(row: &EvalDatasetRow, case_count: usize) -> Value {
    json!({
        "dataset_id": row.dataset_id.to_string(),
        "name": row.name,
        "provenance": row.provenance.as_str(),
        "fixture_hash": row.fixture_hash,
        "approved_by_kind": row.approved_by_kind,
        "approved_by_id": row.approved_by_id,
        "notes": row.notes,
        "case_count": case_count,
        "row_version": row.row_version,
    })
}

fn run_view(row: &EvalRunRow) -> Value {
    json!({
        "run_id": row.run_id.to_string(),
        "dataset_id": row.dataset_id.to_string(),
        "profile_id": row.profile_id,
        "provider": row.provider,
        "model": row.model,
        "max_cost_micros": row.max_cost_micros,
        "max_tokens": row.max_tokens,
        "max_cases": row.max_cases,
        "state": row.state.as_str(),
        "cost_micros": row.cost_micros,
        "tokens": row.tokens,
        "cases_scored": row.cases_scored,
        "cases_passed": row.cases_passed,
        "unsupported_claims": row.unsupported_claims,
        "summary": row.summary,
        "job_id": row.job_id.map(|u| u.to_string()),
        "row_version": row.row_version,
    })
}

// ---------------------------------------------------------------------------
// agent.automation.register — needs-review by construction
// ---------------------------------------------------------------------------

/// `agent.automation.register` — inserts a NEEDS_REVIEW typed
/// automation definition (`policy:manage`). Same-name+content replays;
/// divergent payloads are `IDEMPOTENCY_CONFLICT`.
pub async fn register_automation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    new: &NewAutomation,
) -> Result<Execution, EnterpriseError> {
    require(ctx, capability::POLICY_MANAGE)?;
    // An agent run acts as a person with the capabilities its trigger's work
    // needs, so registering one also needs them (the document trigger drafts
    // bills).
    if new.action_kind == ActionKind::AgentRun {
        let trigger = agent_triggers::parse_action(&new.action)?.trigger;
        agent_triggers::register_gate(|cap| ctx.has_capability(cap), trigger)?;
    }
    let env = envelope(
        ctx,
        command::AUTOMATION_REGISTER,
        idempotency_key,
        json!({
            "name": new.name,
            "profile_id": new.profile_id,
            "worker_principal_id": new.worker_principal_id.map(|u| u.to_string()),
            "book_id": new.book_id.map(|u| u.to_string()),
            "schedule_kind": new.schedule_kind.as_str(),
            "schedule": new.schedule,
            "action_kind": new.action_kind.as_str(),
            "action": new.action,
            "approval_mode": new.approval_mode.as_str(),
            "max_runs": new.max_runs,
        }),
    );
    let new = new.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (row, dup) = schedules::register(tx, &inv.context, &new)
                .await
                .map_err(EnterpriseError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "automation": automation_view(&row),
                    "deduplicated": dup,
                }),
                vec![bid("agent_automations", row.automation_id)],
                vec![effect(
                    effect::AGENT_AUTOMATION,
                    row.automation_id.to_string(),
                    Some(row.automation_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(EnterpriseError::from)
}

// ---------------------------------------------------------------------------
// Transitions — activate / suspend / disable / cancel
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Transition {
    Activate,
    Suspend,
    Disable,
    Cancel,
}

async fn transition_command(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    automation_id: Uuid,
    expect_version: i64,
    transition: Transition,
) -> Result<Execution, EnterpriseError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        operation,
        idempotency_key,
        json!({
            "automation_id": automation_id.to_string(),
            "expect_version": expect_version,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = match transition {
                Transition::Activate => {
                    schedules::activate(tx, &inv.context, &automation_id, expect_version).await
                }
                Transition::Suspend => {
                    schedules::suspend(tx, &inv.context, &automation_id, expect_version).await
                }
                Transition::Disable => {
                    schedules::disable(tx, &inv.context, &automation_id, expect_version).await
                }
                Transition::Cancel => {
                    schedules::cancel(tx, &inv.context, &automation_id, expect_version).await
                }
            }
            .map_err(EnterpriseError::into_command)?;
            Ok(uow::succeeded(
                json!({ "automation": automation_view(&row) }),
                vec![bid("agent_automations", row.automation_id)],
                vec![effect(
                    effect::AGENT_AUTOMATION,
                    row.automation_id.to_string(),
                    Some(format!("{}:{}", row.state.as_str(), row.automation_id)),
                )],
            ))
        })
    })
    .await
    .map_err(EnterpriseError::from)
}

/// `agent.automation.activate` — NEEDS_REVIEW|SUSPENDED → ACTIVE
/// (`policy:manage`). The full profile gate re-runs on the stored action.
pub async fn activate_automation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    automation_id: Uuid,
    expect_version: i64,
) -> Result<Execution, EnterpriseError> {
    transition_command(
        registry,
        ctx,
        command::AUTOMATION_ACTIVATE,
        idempotency_key,
        automation_id,
        expect_version,
        Transition::Activate,
    )
    .await
}

/// `agent.automation.suspend` — ACTIVE → SUSPENDED (`policy:manage`).
pub async fn suspend_automation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    automation_id: Uuid,
    expect_version: i64,
) -> Result<Execution, EnterpriseError> {
    transition_command(
        registry,
        ctx,
        command::AUTOMATION_SUSPEND,
        idempotency_key,
        automation_id,
        expect_version,
        Transition::Suspend,
    )
    .await
}

/// `agent.automation.disable` — {NEEDS_REVIEW,SUSPENDED,ACTIVE} →
/// DISABLED (`policy:manage`) — the explicit review-reject outcome.
pub async fn disable_automation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    automation_id: Uuid,
    expect_version: i64,
) -> Result<Execution, EnterpriseError> {
    transition_command(
        registry,
        ctx,
        command::AUTOMATION_DISABLE,
        idempotency_key,
        automation_id,
        expect_version,
        Transition::Disable,
    )
    .await
}

/// `agent.automation.cancel` — terminal cancel; outstanding emitted
/// jobs are cancel-requested in the same tx (`policy:manage`).
pub async fn cancel_automation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    automation_id: Uuid,
    expect_version: i64,
) -> Result<Execution, EnterpriseError> {
    transition_command(
        registry,
        ctx,
        command::AUTOMATION_CANCEL,
        idempotency_key,
        automation_id,
        expect_version,
        Transition::Cancel,
    )
    .await
}

// ---------------------------------------------------------------------------
// agent.automation.import — legacy ai_automation_definitions
// ---------------------------------------------------------------------------

/// `agent.automation.import` — map one legacy definition onto the typed
/// vocabulary (`policy:manage`). `MAPPED` rows land NEEDS_REVIEW;
/// unmapped rows land DISABLED with reason codes in `import_report`.
pub async fn import_legacy_automation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    definition_id: Uuid,
    profile_id: &str,
    worker_principal_id: Uuid,
    book_id: Option<Uuid>,
) -> Result<Execution, EnterpriseError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::AUTOMATION_IMPORT,
        idempotency_key,
        json!({
            "definition_id": definition_id.to_string(),
            "profile_id": profile_id,
            "worker_principal_id": worker_principal_id.to_string(),
            "book_id": book_id.map(|u| u.to_string()),
        }),
    );
    let profile_id = profile_id.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        let profile_id = profile_id.clone();
        Box::pin(async move {
            let outcome = legacy::import(
                tx,
                &inv.context,
                &definition_id,
                &profile_id,
                &worker_principal_id,
                book_id,
            )
            .await
            .map_err(EnterpriseError::into_command)?;
            let (row, dup) = match outcome {
                ImportOutcome::Imported(r) => (r, false),
                ImportOutcome::Duplicate(r) => (r, true),
            };
            Ok(uow::succeeded(
                json!({
                    "automation": automation_view(&row),
                    "deduplicated": dup,
                }),
                vec![bid("agent_automations", row.automation_id)],
                vec![effect(
                    effect::AGENT_AUTOMATION,
                    row.automation_id.to_string(),
                    Some(format!("import:{}", row.mapping_status.as_str())),
                )],
            ))
        })
    })
    .await
    .map_err(EnterpriseError::from)
}

// ---------------------------------------------------------------------------
// eval surfaces — register_dataset / queue_run / cancel_run
// ---------------------------------------------------------------------------

/// `agent.eval.dataset.register` — approved fixtures only
/// (`policy:manage`). The provenance gate refuses anything outside the
/// approved vocabulary in code, before the schema CHECK.
pub async fn register_eval_dataset(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    new: &NewEvalDataset,
) -> Result<Execution, EnterpriseError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::EVAL_DATASET_REGISTER,
        idempotency_key,
        json!({
            "name": new.name,
            "provenance": new.provenance.as_str(),
            "fixture_hash": new.fixture_hash,
            "approved_by_kind": new.approved_by_kind,
            "approved_by_id": new.approved_by_id,
            "cases": new.cases.len(),
        }),
    );
    let new = new.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (row, case_count) = evals::register_dataset(tx, &inv.context, &new)
                .await
                .map_err(EnterpriseError::into_command)?;
            Ok(uow::succeeded(
                json!({ "dataset": dataset_view(&row, case_count) }),
                vec![bid("agent_eval_datasets", row.dataset_id)],
                vec![effect(
                    effect::AGENT_EVAL_DATASET,
                    row.dataset_id.to_string(),
                    Some(format!("{}:{}", row.provenance.as_str(), row.dataset_id)),
                )],
            ))
        })
    })
    .await
    .map_err(EnterpriseError::from)
}

/// `agent.eval.run.queue` — inserts the QUEUED run + emits its durable
/// job (`policy:manage`). Every cap is mandatory and bounded.
pub async fn queue_eval_run(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    new: &NewEvalRun,
) -> Result<Execution, EnterpriseError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::EVAL_RUN_QUEUE,
        idempotency_key,
        json!({
            "dataset_id": new.dataset_id.to_string(),
            "profile_id": new.profile_id,
            "provider": new.provider,
            "model": new.model,
            "max_cost_micros": new.max_cost_micros,
            "max_tokens": new.max_tokens,
            "max_cases": new.max_cases,
        }),
    );
    let new = new.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (row, job_id) = evals::queue_run(tx, &inv.context, &inv.context.tenant_id(), &new)
                .await
                .map_err(EnterpriseError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "run": run_view(&row),
                    "job_id": job_id.to_string(),
                }),
                vec![bid("agent_eval_runs", row.run_id)],
                vec![effect(
                    effect::AGENT_EVAL_RUN,
                    row.run_id.to_string(),
                    Some(job_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(EnterpriseError::from)
}

// ---------------------------------------------------------------------------
// The dispatch sweep + reads — routing-verified, capability-gated
// ---------------------------------------------------------------------------

/// The production sweep — claims due ACTIVE automations and emits typed
/// jobs, inside one tenant tx. Runs under a worker ctx; the emission
/// journal is the jobs table (dedupe per emission).
pub async fn dispatch_due(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    limit: i64,
) -> Result<Vec<Dispatch>, EnterpriseError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    let tenant_id = ctx.tenant_id();
    let entity_id = ctx.entity_id();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            schedules::dispatch_due(tx, &tenant_id, &entity_id, limit).await
        })
    })
    .await
}

/// What the worker lane needs to know about the `AGENT_RUN` automation that
/// authorised an `agent.run` job: whether it may still run, and the person it
/// acts as. The job's input is a claim; this row is the authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerStanding {
    pub automation_id: Uuid,
    pub trigger: Trigger,
    pub state: AutomationState,
    pub cancel_requested: bool,
    /// Whoever turned the trigger on last; `None` before the first activation.
    pub run_as_user_id: Option<Uuid>,
}

impl TriggerStanding {
    /// A trigger still lets runs it already queued run while it is ACTIVE, and
    /// once it has spent its lifetime budget (EXHAUSTED: the last run is
    /// queued with the state change). Suspended, disabled, cancelled and
    /// unreviewed rows stop them, as does a pending cancel request.
    pub fn runnable(&self) -> bool {
        matches!(
            self.state,
            AutomationState::Active | AutomationState::Exhausted
        ) && !self.cancel_requested
    }
}

/// The standing of the `AGENT_RUN` automation `automation_id`, read for the
/// worker lane under the worker's routing-verified context (like
/// [`dispatch_due`]). `None` when no such row exists for this entity, or the
/// row is not an agent run.
pub async fn trigger_standing(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    automation_id: Uuid,
) -> Result<Option<TriggerStanding>, EnterpriseError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    let entity_id = ctx.entity_id();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            let Some(row) = schedules::load_for_job(tx, &automation_id).await? else {
                return Ok(None);
            };
            if row.entity_id != entity_id || row.action_kind != ActionKind::AgentRun {
                return Ok(None);
            }
            let action = agent_triggers::parse_action(&row.action)?;
            Ok(Some(TriggerStanding {
                automation_id: row.automation_id,
                trigger: action.trigger,
                state: row.state,
                cancel_requested: row.cancel_requested,
                run_as_user_id: row.run_as_user_id,
            }))
        })
    })
    .await
}

/// Cancel a queued/running eval — flags the emitted job and lands the
/// row CANCELLED in the same tx (`policy:manage`).
pub async fn cancel_eval_run(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
    expect_version: i64,
) -> Result<EvalRunRow, EnterpriseError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            evals::cancel_run(tx, &owned, &run_id, expect_version).await
        })
    })
    .await
}

/// One automation by id — `audit:read`.
pub async fn get_automation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    automation_id: Uuid,
) -> Result<Option<Value>, EnterpriseError> {
    let entity_id = ctx.entity_id();
    read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            Ok(schedules::get(tx, &entity_id, &automation_id)
                .await?
                .map(|r| automation_view(&r)))
        })
    })
    .await
}

/// Automations for the entity, optionally state-filtered — `audit:read`.
pub async fn list_automations(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    state: Option<AutomationState>,
    limit: i64,
) -> Result<Vec<Value>, EnterpriseError> {
    let entity_id = ctx.entity_id();
    read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = schedules::list(tx, &entity_id, state, limit).await?;
            Ok(rows.iter().map(automation_view).collect())
        })
    })
    .await
}

/// One eval dataset by id (with its cases) — `audit:read`.
pub async fn get_eval_dataset(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    dataset_id: Uuid,
) -> Result<Option<Value>, EnterpriseError> {
    let entity_id = ctx.entity_id();
    read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            match evals::get_dataset(tx, &entity_id, &dataset_id).await? {
                Some(d) => {
                    let cases =
                        evals::list_cases(tx, &d.dataset_id, None, MAX_EVAL_CASES as i64).await?;
                    Ok(Some(dataset_view(&d, cases.len())))
                }
                None => Ok(None),
            }
        })
    })
    .await
}

/// One eval run by id — `audit:read`.
pub async fn get_eval_run(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
) -> Result<Option<Value>, EnterpriseError> {
    let entity_id = ctx.entity_id();
    read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            Ok(evals::get_run(tx, &entity_id, &run_id)
                .await?
                .map(|r| run_view(&r)))
        })
    })
    .await
}

/// Job journal states for one automation — `audit:read` (the jobs
/// table is the canonical emitted-run journal).
pub async fn automation_jobs(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    automation_id: Uuid,
) -> Result<Vec<Value>, EnterpriseError> {
    read_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let states = schedules::job_states(tx, &automation_id).await?;
            Ok(states
                .iter()
                .map(|(id, state)| json!({"job_id": id.to_string(), "state": state}))
                .collect())
        })
    })
    .await
}

/// The declared profile set — the registry listing surface.
pub fn list_profiles() -> Vec<Value> {
    profiles::profiles()
        .iter()
        .map(|p: &AgentProfile| {
            json!({
                "id": p.id,
                "version": p.version,
                "domain": p.domain,
                "description": p.description,
                "tools": p.tools,
                "modes": p.modes,
                "capability_ceiling": p.capability_ceiling,
                "max_effect": p.max_effect.as_str(),
                "max_items": p.max_items,
                "budget_rows": p.budget_rows,
            })
        })
        .collect()
}

/// Shared tenant-scoped read — `audit:read` + routing + binding verify.
async fn read_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, EnterpriseError>
where
    T: 'static,
    F: Send
        + 'static
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        )
            -> Pin<Box<dyn Future<Output = Result<T, EnterpriseError>> + Send + 'c>>,
{
    require(ctx, capability::AUDIT_READ)?;
    let target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            f(tx).await
        })
    })
    .await
}
