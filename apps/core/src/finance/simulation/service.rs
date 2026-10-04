//! `simulation.*` service surface — the command perimeter + read
//! perimeter for the isolated scenario engine (§15.4).
//!
//! Capability mapping (the fixed §8.1 vocabulary):
//! - `simulation.scenario.open` / `.post` / `.run` → `report:export`
//!   (scenario artifacts are exportable analysis output)
//! - `simulation.scenario.apply` → `journal:post` — the only op that
//!   mints real-world proposal material, gated by the same capability
//!   the promoted operation (`journal.post`) requires; promotion still
//!   produces APPROVALS, never journals — the normal decide path
//!   stands between the proposal and any booked entry.
//! - every read fn → `audit:read`.
//!
//! Isolation contract (the three enforcement legs of §15.4):
//! - **types**: domain work below this file takes `&SimulationContext`
//!   (a one-way downgrade of the resolved context — no capabilities,
//!   no route, no claims, no path back);
//! - **service registration**: `simulation.*` ops register their own
//!   handlers here — nothing in the lane is registered into the
//!   posting/provider/payment surfaces, and no op touches `events`,
//!   `projected_ledger_entries` or the `book_*` projections;
//! - **storage**: post/run/apply handlers first `SET LOCAL
//!   app.simulation_run = 'on'`, engaging the authoritative-write
//!   guard triggers — any write to a real financial table inside the
//!   scenario transaction raises, hostile code included.
//!
//! Experimental boundary: this lane is NOT a prerequisite for SME
//! release and never widens authority.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::reporting::sme::snapshot::pin_read_snapshot;
use crate::finance::workflow::{approval, types::NewApproval};

use super::apply;
use super::baseline::{self, Materialize};
use super::context::SimulationContext;
use super::diff;
use super::digest;
use super::error::SimulationError;
use super::hypothetical;
use super::pin;
use super::rows;
use super::types::*;

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), SimulationError> {
    if ctx.has_capability(cap) {
        Ok(())
    } else {
        Err(SimulationError::forbidden(format!("capability:{cap}")))
    }
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: Value,
    target: Option<CommandTarget>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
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

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: None,
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn bid(kind: &str, id: Uuid) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

/// Engage the storage-level isolation: transaction-local GUC the
/// authoritative-write guard triggers test. Dies with the transaction.
async fn engage_simulation_guard(tx: &DatabaseTransaction) -> Result<(), SimulationError> {
    tx.execute_unprepared(&format!("SET LOCAL {SIMULATION_GUC} = 'on'"))
        .await?;
    Ok(())
}

/// Engage the database-side time cap for a bounded run.
async fn engage_statement_timeout(
    tx: &DatabaseTransaction,
    limits: &SimulationLimits,
) -> Result<(), SimulationError> {
    if let Some(ms) = limits.max_statement_ms {
        tx.execute_unprepared(&format!("SET LOCAL statement_timeout = {ms}"))
            .await?;
    }
    Ok(())
}

/// The lane's read-only transaction wrapper — `REPEATABLE READ,
/// READ ONLY` pinned before the binding check (C08 convention).
async fn with_snapshot_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, SimulationError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, SimulationError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            pin_read_snapshot(tx)
                .await
                .map_err(|e| SimulationError::new(e.code(), e.reason(), e.next_action()))?;
            verify_execution_binding(tx, &owned).await?;
            f(tx).await
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// simulation.scenario.open  (report:export)
// ---------------------------------------------------------------------------

/// Open a scenario pinned to an X03 snapshot manifest — the ONLY way a
/// scenario can exist; every later artifact discloses this basis.
pub async fn open_scenario(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: OpenSpec,
) -> Result<Execution, SimulationError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let limits = spec.limits.clone().unwrap_or_default();
    let env = envelope(
        ctx,
        command::SCENARIO_OPEN,
        idempotency_key,
        json!({
            "manifest_id": spec.manifest_id.to_string(),
            "label": spec.label,
            "assumptions": spec.assumptions,
            "limits": limits.to_json(),
        }),
        Some(CommandTarget {
            resource_kind: "temporal_snapshot_manifests".to_string(),
            resource_id: spec.manifest_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let book_id = inv
                .context
                .book_id()
                .ok_or_else(|| SimulationError::forbidden("book_required").into_command())?;
            if spec.label.trim().is_empty() || spec.label.len() > 200 {
                return Err(SimulationError::forbidden("label_bound").into_command());
            }
            // The pin: a stored X03 manifest for THIS entity covering
            // THIS book — never a live-table read.
            let manifest = pin::load_pinned(tx, entity_id, spec.manifest_id)
                .await
                .map_err(SimulationError::into_command)?
                .ok_or_else(|| {
                    SimulationError::not_found("temporal_snapshot_manifests", spec.manifest_id)
                        .into_command()
                })?;
            if !manifest.heads.contains_key(&book_id)
                || !manifest.books.iter().any(|b| b.book_id == book_id)
            {
                return Err(SimulationError::forbidden("book_not_in_manifest").into_command());
            }
            let source_cutoff = rows::source_cutoff_json(&manifest);
            let scenario_id = digest::scenario_identity(&inv.command_id);
            rows::insert_scenario(
                tx,
                &rows::ScenarioInsert {
                    scenario_id,
                    entity_id,
                    book_id,
                    manifest_id: manifest.manifest_id,
                    label: spec.label.clone(),
                    assumptions: spec.assumptions.clone(),
                    limits: limits.clone(),
                    source_cutoff: source_cutoff.clone(),
                    created_command_id: inv.command_id,
                    created_by: inv.context.principal().id().to_string(),
                },
            )
            .await
            .map_err(SimulationError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "scenario_id": scenario_id.to_string(),
                    "manifest_id": manifest.manifest_id.to_string(),
                    "book_id": book_id.to_string(),
                    "status": STATUS_OPEN,
                    "label": spec.label,
                    "assumptions": spec.assumptions,
                    "limits": limits.to_json(),
                    "source_cutoff": source_cutoff,
                    "disclosure": SCENARIO_DISCLOSURE,
                    "spec_version": SPEC_VERSION,
                }),
                vec![bid("SIMULATION_SCENARIO", scenario_id)],
                vec![effect(
                    "SIMULATION_SCENARIO",
                    "scenario:0".into(),
                    Some(book_id),
                    Some(scenario_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(SimulationError::from)
}

// ---------------------------------------------------------------------------
// simulation.scenario.post  (report:export)
// ---------------------------------------------------------------------------

/// Append one validated hypothetical journal to a scenario — the
/// posting validator (`plan::decode`) runs verbatim; writes land only
/// in `simulation_journal_*` rows.
pub async fn post_journal(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PostSpec,
) -> Result<Execution, SimulationError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let mut env = envelope(
        ctx,
        command::SCENARIO_POST,
        idempotency_key,
        json!({
            "scenario_id": spec.scenario_id.to_string(),
            "journal": spec.journal_payload,
        }),
        Some(CommandTarget {
            resource_kind: "simulation_scenarios".to_string(),
            resource_id: spec.scenario_id.to_string(),
            expected_version: None,
        }),
    );
    env.source_refs = spec.source_refs.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let scenario = rows::get_scenario_for_update(tx, entity_id, spec.scenario_id)
                .await
                .map_err(SimulationError::into_command)?
                .ok_or_else(|| {
                    SimulationError::not_found("simulation_scenarios", spec.scenario_id)
                        .into_command()
                })?;
            if scenario.status != STATUS_OPEN {
                return Err(
                    SimulationError::forbidden("scenario_not_open").into_command(),
                );
            }
            if Some(scenario.book_id) != inv.context.book_id() {
                return Err(
                    SimulationError::forbidden("book_scope_mismatch").into_command(),
                );
            }
            // Storage-level isolation + the downgrade for the domain fn.
            engage_simulation_guard(tx)
                .await
                .map_err(SimulationError::into_command)?;
            let sim = SimulationContext::derive(&inv.context);
            let batch = hypothetical::validate_and_persist(
                tx,
                &sim,
                scenario.scenario_id,
                scenario.book_id,
                &spec.journal_payload,
                inv.command_id,
            )
            .await
            .map_err(SimulationError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "batch_id": batch.batch_id.to_string(),
                    "scenario_id": scenario.scenario_id.to_string(),
                    "ordinal": batch.ordinal,
                    "status": BATCH_HYPOTHETICAL,
                    "line_count": batch.line_count,
                    "disclosure": SCENARIO_DISCLOSURE,
                }),
                vec![bid("SIMULATION_BATCH", batch.batch_id)],
                vec![effect(
                    "SIMULATION_BATCH",
                    format!("scenario-journal:{}", batch.ordinal),
                    Some(scenario.book_id),
                    Some(batch.batch_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(SimulationError::from)
}

// ---------------------------------------------------------------------------
// simulation.scenario.run  (report:export)
// ---------------------------------------------------------------------------

/// Execute the bounded fold: materialize the pinned baseline (first
/// run), enforce the row/time caps, produce the terminal run row and —
/// on COMPLETED — the diff report. A cap breach parks the run instead
/// of running unbounded.
pub async fn run_scenario(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RunSpec,
) -> Result<Execution, SimulationError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let env = envelope(
        ctx,
        command::SCENARIO_RUN,
        idempotency_key,
        json!({"scenario_id": spec.scenario_id.to_string()}),
        Some(CommandTarget {
            resource_kind: "simulation_scenarios".to_string(),
            resource_id: spec.scenario_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let scenario = rows::get_scenario_for_update(tx, entity_id, spec.scenario_id)
                .await
                .map_err(SimulationError::into_command)?
                .ok_or_else(|| {
                    SimulationError::not_found("simulation_scenarios", spec.scenario_id)
                        .into_command()
                })?;
            if scenario.status != STATUS_OPEN {
                return Err(
                    SimulationError::forbidden("scenario_not_open").into_command(),
                );
            }
            if Some(scenario.book_id) != inv.context.book_id() {
                return Err(
                    SimulationError::forbidden("book_scope_mismatch").into_command(),
                );
            }
            let limits = scenario.limits.clone();
            engage_simulation_guard(tx)
                .await
                .map_err(SimulationError::into_command)?;
            engage_statement_timeout(tx, &limits)
                .await
                .map_err(SimulationError::into_command)?;
            let sim = SimulationContext::derive(&inv.context);
            let run_id = digest::run_identity(&inv.command_id);
            let run_seq = rows::next_run_seq(tx, scenario.scenario_id)
                .await
                .map_err(SimulationError::into_command)?;

            // Phase 1 — the pin, copied into the namespace (bounded).
            let mut baseline_count = scenario.baseline_line_count;
            if !scenario.baseline_materialized {
                let manifest = pin::load_pinned(tx, entity_id, scenario.manifest_id)
                    .await
                    .map_err(SimulationError::into_command)?
                    .ok_or_else(|| {
                        SimulationError::not_found(
                            "temporal_snapshot_manifests",
                            scenario.manifest_id,
                        )
                        .into_command()
                    })?;
                match baseline::materialize(
                    tx,
                    scenario.scenario_id,
                    scenario.book_id,
                    &manifest,
                    &limits,
                )
                .await
                .map_err(SimulationError::into_command)?
                {
                    Materialize::Exceeds { counted, cap } => {
                        let reason = format!("baseline_line_cap:{counted}>{cap}");
                        rows::insert_run(
                            tx,
                            &rows::RunInsert {
                                run_id,
                                scenario_id: scenario.scenario_id,
                                run_seq,
                                status: RUN_PARKED.to_string(),
                                parked_reason: Some(reason.clone()),
                                limits_snapshot: limits.to_json(),
                                baseline_line_count: counted,
                                hypothetical_line_count: 0,
                                batch_count: 0,
                                statement_timeout_ms: limits.max_statement_ms,
                                assumptions: scenario.assumptions.clone(),
                                source_cutoff: scenario.source_cutoff.clone(),
                                created_command_id: inv.command_id,
                                created_by: sim.principal_label().to_string(),
                            },
                        )
                        .await
                        .map_err(SimulationError::into_command)?;
                        return Ok(uow::succeeded(
                            json!({
                                "run_id": run_id.to_string(),
                                "scenario_id": scenario.scenario_id.to_string(),
                                "run_seq": run_seq,
                                "status": RUN_PARKED,
                                "parked_reason": reason,
                                "disclosure": SCENARIO_DISCLOSURE,
                            }),
                            vec![bid("SIMULATION_RUN", run_id)],
                            vec![effect(
                                "SIMULATION_RUN",
                                format!("scenario-run:{run_seq}"),
                                Some(scenario.book_id),
                                Some(run_id.to_string()),
                            )],
                        ));
                    }
                    Materialize::Done(n) => {
                        baseline_count = n;
                        if !rows::set_baseline_materialized(
                            tx,
                            scenario.scenario_id,
                            scenario.row_version,
                            n,
                        )
                        .await
                        .map_err(SimulationError::into_command)?
                        {
                            return Err(SimulationError::version_conflict(
                                "simulation_scenarios",
                                scenario.scenario_id,
                            )
                            .into_command());
                        }
                    }
                }
            }

            // Phase 2 — hypothetical-side caps before the fold.
            let hypo_count = rows::count_hypothetical_lines(tx, scenario.scenario_id)
                .await
                .map_err(SimulationError::into_command)?;
            let batches = rows::list_batches(tx, scenario.scenario_id)
                .await
                .map_err(SimulationError::into_command)?;
            let batch_count = batches.len() as i64;
            if hypo_count > limits.max_hypothetical_lines
                || batch_count > limits.max_batches
            {
                let reason = if hypo_count > limits.max_hypothetical_lines {
                    format!(
                        "hypothetical_line_cap:{}>{}",
                        hypo_count, limits.max_hypothetical_lines
                    )
                } else {
                    format!("batch_cap:{}>{}", batch_count, limits.max_batches)
                };
                rows::insert_run(
                    tx,
                    &rows::RunInsert {
                        run_id,
                        scenario_id: scenario.scenario_id,
                        run_seq,
                        status: RUN_PARKED.to_string(),
                        parked_reason: Some(reason.clone()),
                        limits_snapshot: limits.to_json(),
                        baseline_line_count: baseline_count,
                        hypothetical_line_count: hypo_count,
                        batch_count,
                        statement_timeout_ms: limits.max_statement_ms,
                        assumptions: scenario.assumptions.clone(),
                        source_cutoff: scenario.source_cutoff.clone(),
                        created_command_id: inv.command_id,
                        created_by: sim.principal_label().to_string(),
                    },
                )
                .await
                .map_err(SimulationError::into_command)?;
                return Ok(uow::succeeded(
                    json!({
                        "run_id": run_id.to_string(),
                        "scenario_id": scenario.scenario_id.to_string(),
                        "run_seq": run_seq,
                        "status": RUN_PARKED,
                        "parked_reason": reason,
                        "disclosure": SCENARIO_DISCLOSURE,
                    }),
                    vec![bid("SIMULATION_RUN", run_id)],
                    vec![effect(
                        "SIMULATION_RUN",
                        format!("scenario-run:{run_seq}"),
                        Some(scenario.book_id),
                        Some(run_id.to_string()),
                    )],
                ));
            }

            // Phase 3 — the fold over scenario-store rows only.
            let folded = diff::fold(tx, scenario.scenario_id)
                .await
                .map_err(SimulationError::into_command)?;
            let report_id = digest::report_identity(&run_id);
            rows::insert_run(
                tx,
                &rows::RunInsert {
                    run_id,
                    scenario_id: scenario.scenario_id,
                    run_seq,
                    status: RUN_COMPLETED.to_string(),
                    parked_reason: None,
                    limits_snapshot: limits.to_json(),
                    baseline_line_count: baseline_count,
                    hypothetical_line_count: hypo_count,
                    batch_count,
                    statement_timeout_ms: limits.max_statement_ms,
                    assumptions: scenario.assumptions.clone(),
                    source_cutoff: scenario.source_cutoff.clone(),
                    created_command_id: inv.command_id,
                    created_by: sim.principal_label().to_string(),
                },
            )
            .await
            .map_err(SimulationError::into_command)?;
            rows::insert_diff_report(
                tx,
                report_id,
                run_id,
                scenario.scenario_id,
                &folded,
                &scenario.assumptions,
                &scenario.source_cutoff,
            )
            .await
            .map_err(SimulationError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "run_id": run_id.to_string(),
                    "report_id": report_id.to_string(),
                    "scenario_id": scenario.scenario_id.to_string(),
                    "run_seq": run_seq,
                    "status": RUN_COMPLETED,
                    "baseline_line_count": baseline_count,
                    "hypothetical_line_count": hypo_count,
                    "batch_count": batch_count,
                    "diff": folded,
                    "assumptions": scenario.assumptions,
                    "source_cutoff": scenario.source_cutoff,
                    "disclosure": SCENARIO_DISCLOSURE,
                }),
                vec![bid("SIMULATION_RUN", run_id), bid("SIMULATION_DIFF_REPORT", report_id)],
                vec![
                    effect(
                        "SIMULATION_RUN",
                        format!("scenario-run:{run_seq}"),
                        Some(scenario.book_id),
                        Some(run_id.to_string()),
                    ),
                    effect(
                        "SIMULATION_DIFF_REPORT",
                        "report:0".into(),
                        Some(scenario.book_id),
                        Some(report_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(SimulationError::from)
}

// ---------------------------------------------------------------------------
// simulation.scenario.apply  (journal:post)
// ---------------------------------------------------------------------------

/// Promote a scenario's hypothetical batches into a reviewed set of
/// REAL-WORLD PROPOSALS — one `approvals` row (+ approver WorkItem) per
/// batch binding its verbatim `journal.post` intent. No journal, event,
/// head or balance row is ever written here; the normal decide +
/// command path decides what, if anything, executes.
pub async fn apply_scenario(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ApplySpec,
) -> Result<Execution, SimulationError> {
    require(ctx, capability::JOURNAL_POST)?;
    if spec.request_nonce < 1 {
        return Err(SimulationError::forbidden("request_nonce_invalid"));
    }
    if !spec.approver_spec.is_object() {
        return Err(SimulationError::forbidden("approver_spec_shape"));
    }
    let env = envelope(
        ctx,
        command::SCENARIO_APPLY,
        idempotency_key,
        json!({
            "scenario_id": spec.scenario_id.to_string(),
            "approver_spec": spec.approver_spec,
            "ttl_secs": spec.ttl_secs,
            "request_nonce": spec.request_nonce,
        }),
        Some(CommandTarget {
            resource_kind: "simulation_scenarios".to_string(),
            resource_id: spec.scenario_id.to_string(),
            expected_version: None,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let scenario = rows::get_scenario_for_update(tx, entity_id, spec.scenario_id)
                .await
                .map_err(SimulationError::into_command)?
                .ok_or_else(|| {
                    SimulationError::not_found("simulation_scenarios", spec.scenario_id)
                        .into_command()
                })?;
            if scenario.status != STATUS_OPEN {
                return Err(
                    SimulationError::forbidden("scenario_not_open").into_command(),
                );
            }
            if Some(scenario.book_id) != inv.context.book_id() {
                return Err(
                    SimulationError::forbidden("book_scope_mismatch").into_command(),
                );
            }
            engage_simulation_guard(tx)
                .await
                .map_err(SimulationError::into_command)?;
            let batches = rows::list_batches(tx, scenario.scenario_id)
                .await
                .map_err(SimulationError::into_command)?;
            let plans = apply::plan_promotions(&entity_id, &scenario.book_id, &batches);
            if plans.is_empty() {
                return Err(
                    SimulationError::forbidden("nothing_to_promote").into_command(),
                );
            }
            let latest_run = rows::latest_run(tx, scenario.scenario_id)
                .await
                .map_err(SimulationError::into_command)?;
            let run_version = latest_run.as_ref().map(|r| r.run_seq as i64);
            let run_id = latest_run.as_ref().map(|r| r.run_id);
            let policy_versions = scenario
                .source_cutoff
                .get("policy_versions")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let mut proposals = Vec::with_capacity(plans.len());
            for plan in plans {
                // The REAL approval kernel — bound to this batch's
                // verbatim journal.post intent. A proposal, never a
                // journal: nothing booked until the decide path runs.
                let outcome = approval::request(
                    tx,
                    &inv.context,
                    &NewApproval {
                        operation: apply::PROMOTED_OPERATION.to_string(),
                        contract_version: apply::PROMOTED_CONTRACT_VERSION,
                        bound_digest: plan.bound_digest.clone(),
                        source_kind: Some("simulation_scenario".to_string()),
                        source_id: Some(scenario.scenario_id.to_string()),
                        source_version: run_version,
                        amount: Some(plan.amount.clone()),
                        currency: Some(plan.currency.clone()),
                        beneficiary_id: None,
                        beneficiary_revision: None,
                        policy_versions: policy_versions.clone(),
                        approver_spec: spec.approver_spec.clone(),
                        ttl_secs: spec.ttl_secs,
                        impact_preview: plan.impact_preview.clone(),
                        proposal_ref: Some(plan.batch_id.to_string()),
                        request_nonce: spec.request_nonce,
                        create_work_item: true,
                        book_id: Some(scenario.book_id),
                    },
                )
                .await
                .map_err(|e| {
                    SimulationError::new(e.code(), e.reason(), "authorize").into_command()
                })?;
                let proposal_id = digest::proposal_identity(&inv.command_id, &plan.batch_id);
                rows::insert_proposal(
                    tx,
                    &rows::ProposalInsert {
                        proposal_id,
                        scenario_id: scenario.scenario_id,
                        batch_id: plan.batch_id,
                        run_id,
                        approval_id: outcome.approval.approval_id,
                        operation: apply::PROMOTED_OPERATION.to_string(),
                        contract_version: apply::PROMOTED_CONTRACT_VERSION,
                        bound_digest: plan.bound_digest.clone(),
                        payload: plan.payload.clone(),
                        created_command_id: inv.command_id,
                    },
                )
                .await
                .map_err(SimulationError::into_command)?;
                // HYPOTHETICAL → PROMOTED under CAS — a batch promotes once.
                let batch_row_version = batches
                    .iter()
                    .find(|b| b.batch_id == plan.batch_id)
                    .map(|b| b.row_version)
                    .unwrap_or(1);
                if !rows::cas_batch_status(
                    tx,
                    plan.batch_id,
                    batch_row_version,
                    BATCH_PROMOTED,
                )
                .await
                .map_err(SimulationError::into_command)?
                {
                    return Err(SimulationError::version_conflict(
                        "simulation_journal_batches",
                        plan.batch_id,
                    )
                    .into_command());
                }
                proposals.push(json!({
                    "proposal_id": proposal_id.to_string(),
                    "approval_id": outcome.approval.approval_id.to_string(),
                    "work_item_id": outcome.work_item_id.map(|w| w.to_string()),
                    "batch_id": plan.batch_id.to_string(),
                    "operation": apply::PROMOTED_OPERATION,
                    "bound_digest": plan.bound_digest,
                    "deduplicated": outcome.deduplicated,
                }));
            }
            if !rows::cas_scenario_status(
                tx,
                scenario.scenario_id,
                scenario.row_version,
                STATUS_PROMOTED,
            )
            .await
            .map_err(SimulationError::into_command)?
            {
                return Err(SimulationError::version_conflict(
                    "simulation_scenarios",
                    scenario.scenario_id,
                )
                .into_command());
            }
            Ok(uow::succeeded(
                json!({
                    "scenario_id": scenario.scenario_id.to_string(),
                    "status": STATUS_PROMOTED,
                    "promoted": proposals.len(),
                    "proposals": proposals,
                    "disclosure": SCENARIO_DISCLOSURE,
                }),
                vec![bid("SIMULATION_SCENARIO", scenario.scenario_id)],
                vec![effect(
                    "SIMULATION_PROMOTION",
                    "promotion:0".into(),
                    Some(scenario.book_id),
                    Some(scenario.scenario_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(SimulationError::from)
}

// ---------------------------------------------------------------------------
// read perimeter  (audit:read)
// ---------------------------------------------------------------------------

/// `simulation.scenario.get` — the scenario header with its disclosed
/// pin, read inside a pinned snapshot.
pub async fn get_scenario(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    scenario_id: Uuid,
) -> Result<Value, SimulationError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let s = rows::get_scenario(tx, entity_id, scenario_id)
                .await?
                .ok_or_else(|| {
                    SimulationError::not_found("simulation_scenarios", scenario_id)
                })?;
            Ok(rows::scenario_json(&s))
        })
    })
    .await
}

/// `simulation.scenario.list` — newest-first scenario page.
pub async fn list_scenarios(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    limit: Option<i64>,
) -> Result<Value, SimulationError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let lim = limit.unwrap_or(50).clamp(1, 200);
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows_ = rows::list_scenarios(tx, entity_id, lim).await?;
            Ok(json!({
                "spec_version": SPEC_VERSION,
                "scenarios": rows_.iter().map(rows::scenario_json).collect::<Vec<_>>(),
                "disclosure": SCENARIO_DISCLOSURE,
            }))
        })
    })
    .await
}

/// `simulation.scenario.batches` — the scenario's hypothetical batches.
pub async fn list_batches(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    scenario_id: Uuid,
) -> Result<Value, SimulationError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let s = rows::get_scenario(tx, entity_id, scenario_id)
                .await?
                .ok_or_else(|| {
                    SimulationError::not_found("simulation_scenarios", scenario_id)
                })?;
            let batches = rows::list_batches(tx, scenario_id).await?;
            Ok(json!({
                "spec_version": SPEC_VERSION,
                "scenario_id": s.scenario_id.to_string(),
                "batches": batches.iter().map(rows::batch_json).collect::<Vec<_>>(),
                "disclosure": SCENARIO_DISCLOSURE,
            }))
        })
    })
    .await
}

/// `simulation.runs.list` — newest-first run page for a scenario.
pub async fn list_runs(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    scenario_id: Uuid,
    limit: Option<i64>,
) -> Result<Value, SimulationError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let lim = limit.unwrap_or(50).clamp(1, 200);
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            // Entity-scoped scenario check first (no cross-entity leak).
            rows::get_scenario(tx, entity_id, scenario_id)
                .await?
                .ok_or_else(|| {
                    SimulationError::not_found("simulation_scenarios", scenario_id)
                })?;
            let rows_ = rows::list_runs(tx, scenario_id, lim).await?;
            Ok(json!({
                "spec_version": SPEC_VERSION,
                "scenario_id": scenario_id.to_string(),
                "runs": rows_.iter().map(rows::run_json).collect::<Vec<_>>(),
                "disclosure": SCENARIO_DISCLOSURE,
            }))
        })
    })
    .await
}

/// `simulation.diff_report.get` — a run's diff report.
pub async fn get_diff_report(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    scenario_id: Uuid,
    run_id: Uuid,
) -> Result<Value, SimulationError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            // Entity-scoped scenario check first (no cross-entity leak).
            rows::get_scenario(tx, entity_id, scenario_id)
                .await?
                .ok_or_else(|| {
                    SimulationError::not_found("simulation_scenarios", scenario_id)
                })?;
            let report = rows::get_diff_report(tx, scenario_id, run_id)
                .await?
                .ok_or_else(|| {
                    SimulationError::not_found("simulation_diff_reports", run_id)
                })?;
            Ok(report)
        })
    })
    .await
}

/// `simulation.proposals.list` — the promotion ledger for a scenario.
pub async fn list_proposals(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    scenario_id: Uuid,
    limit: Option<i64>,
) -> Result<Value, SimulationError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    let lim = limit.unwrap_or(50).clamp(1, 200);
    with_snapshot_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            rows::get_scenario(tx, entity_id, scenario_id)
                .await?
                .ok_or_else(|| {
                    SimulationError::not_found("simulation_scenarios", scenario_id)
                })?;
            let rows_ = rows::list_proposals(tx, scenario_id, lim).await?;
            Ok(json!({
                "spec_version": SPEC_VERSION,
                "scenario_id": scenario_id.to_string(),
                "proposals": rows_,
                "disclosure": SCENARIO_DISCLOSURE,
            }))
        })
    })
    .await
}
