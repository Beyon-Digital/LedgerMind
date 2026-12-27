//! Close-domain command service — every mutation flows through
//! `uow::execute` on the entity's own plane (P06): authz fence -> claim
//! -> receipt claim -> handler -> effects + receipt + audit. Denials
//! are recorded outcomes (`uow::recorded`), never silent exceptions;
//! success lands `uow::succeeded` with deterministic effect
//! identities.
//!
//! The gate's lock protocol is what serializes a posting/close race:
//! `close.period.commit` takes the period row `FOR UPDATE` before
//! re-evaluating every check — postings take the same row `FOR SHARE`
//! via `period_guard_for`; one side waits, the other commits, and a
//! posting either lands in-period or rejects PERIOD_CLOSED.
//!
//! `close.period.reopen` is the privileged path: `period:reopen`
//! capability AND a bound APPROVED P10 approval verified + consumed
//! inside the same transaction.

use serde_json::json;
use uuid::Uuid;

use crate::db::registry::DbRegistry;
use crate::db::routing::{self, Target};
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::{self, AccountingDate};

use super::checks::CheckScope;
use super::definitions;
use super::error::CloseError;
use super::gate::{self, CommitStage};
use super::readiness;
use super::reopen;
use super::rows;
use super::runs;
use super::types::*;

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), CloseError> {
    if !ctx.has_capability(cap) {
        return Err(CloseError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
    approval_id: Option<Uuid>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: CONTRACT_V1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

fn definition_target(definition_id: &Uuid) -> CommandTarget {
    CommandTarget {
        resource_kind: "close_definitions".to_string(),
        resource_id: definition_id.to_string(),
        expected_version: None,
    }
}

fn run_target(run_id: &Uuid) -> CommandTarget {
    CommandTarget {
        resource_kind: "close_runs".to_string(),
        resource_id: run_id.to_string(),
        expected_version: None,
    }
}

fn period_target(period_id: &Uuid) -> CommandTarget {
    CommandTarget {
        resource_kind: "fiscal_periods".to_string(),
        resource_id: period_id.to_string(),
        expected_version: None,
    }
}

fn evaluator(ctx: &ResolvedExecutionContext) -> (String, Uuid) {
    (ctx.principal().kind_str().to_string(), ctx.principal().id())
}

/// Every close command is book-scoped — a context without a bound book
/// is a wiring error, not a permission problem.
fn require_book(ctx: &ResolvedExecutionContext) -> Result<Uuid, CloseError> {
    ctx.book_id()
        .ok_or_else(|| CloseError::forbidden("book_unbound"))
}

/// Read-side transaction helper — same shape as the sibling lanes
/// (routing open + execution-binding verification inside the tenant tx).
async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, CloseError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c sea_orm::DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, CloseError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route())
        .await
        .map_err(CloseError::from)?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(CloseError::from)?;
            f(tx).await
        })
    })
    .await
}

fn checks_json(checks: &[CheckSpec]) -> serde_json::Value {
    json!(checks
        .iter()
        .map(|c| json!({
            "check_key": c.check_key,
            "kind": c.kind.as_str(),
            "level": c.level.as_str(),
            "params": c.params,
            "evidence_required": c.evidence_required,
            "waivable": c.waivable,
        }))
        .collect::<Vec<_>>())
}

fn definition_json(d: &CloseDefinition) -> serde_json::Value {
    json!({
        "definition_id": d.definition_id.to_string(),
        "entity_id": d.entity_id.to_string(),
        "book_id": d.book_id.to_string(),
        "code": d.code,
        "name": d.name,
        "owner": d.owner,
        "required_signoffs": d.required_signoffs,
        "exception_policy": d.exception_policy,
        "status": d.status.as_str(),
        "version": d.version,
        "row_version": d.row_version,
    })
}

fn run_json(r: &CloseRun) -> serde_json::Value {
    json!({
        "run_id": r.run_id.to_string(),
        "entity_id": r.entity_id.to_string(),
        "book_id": r.book_id.to_string(),
        "fiscal_period_id": r.fiscal_period_id.to_string(),
        "definition_id": r.definition_id.to_string(),
        "definition_version": r.definition_version,
        "status": r.status.as_str(),
        "commit_snapshot_id": r.commit_snapshot_id.map(|u| u.to_string()),
        "committed_command_id": r.committed_command_id.map(|u| u.to_string()),
        "reopened_command_id": r.reopened_command_id.map(|u| u.to_string()),
        "reopen_reason": r.reopen_reason,
        "row_version": r.row_version,
    })
}

fn outcome_json(outcomes: &[CheckOutcome]) -> serde_json::Value {
    json!(outcomes
        .iter()
        .map(|o| json!({
            "check_key": o.check_key,
            "kind": o.kind.as_str(),
            "level": o.level.as_str(),
            "verdict": o.verdict.as_str(),
            "source_version": o.source_version,
            "detail": o.detail,
        }))
        .collect::<Vec<_>>())
}

// ---------------------------------------------------------------------------
// close.definition.*
// ---------------------------------------------------------------------------

/// `close.definition.create` — `entity:manage`.
pub async fn definition_create(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DefinitionCreateSpec,
) -> Result<Execution, CloseError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let book = require_book(ctx)?;
    let definition_id = rows::definition_id(&ctx.entity_id(), &book, &spec.code);
    let env = envelope(
        ctx,
        command::DEFINITION_CREATE,
        idempotency_key,
        json!({
            "code": spec.code,
            "name": spec.name,
            "owner": spec.owner,
            "required_signoffs": spec.required_signoffs,
            "exception_policy": spec.exception_policy,
            "activate": spec.activate,
            "checks": checks_json(&spec.checks),
        }),
        Some(definition_target(&definition_id)),
        None,
    );
    let spec_owned = spec.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        let spec = spec_owned.clone();
        Box::pin(async move {
            let (row, checks) = definitions::create(
                tx,
                inv.context.entity_id(),
                inv.context
                    .book_id()
                    .ok_or_else(|| CloseError::forbidden("book_unbound").into_command())?,
                &inv.command_id,
                &spec,
            )
            .await
            .map_err(CloseError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "definition": definition_json(&row),
                    "check_count": checks.len(),
                }),
                vec![bid("close_definitions", row.definition_id)],
                vec![effect(
                    effect::DEFINITION,
                    format!("close-def:{}:create", row.definition_id),
                    Some(row.book_id),
                    Some(row.definition_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

/// `close.definition.revise` — `entity:manage`. A full replacement check
/// set under `version + 1`; already-pinned runs keep their version.
pub async fn definition_revise(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DefinitionReviseSpec,
) -> Result<Execution, CloseError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let env = envelope(
        ctx,
        command::DEFINITION_REVISE,
        idempotency_key,
        json!({
            "definition_id": spec.definition_id.to_string(),
            "expected_version": spec.expected_version,
            "name": spec.name,
            "owner": spec.owner,
            "required_signoffs": spec.required_signoffs,
            "exception_policy": spec.exception_policy,
            "checks": checks_json(&spec.checks),
        }),
        Some(definition_target(&spec.definition_id)),
        None,
    );
    let spec_owned = spec.clone();
    uow::execute(registry, ctx, env, move |tx, inv| {
        let spec = spec_owned.clone();
        Box::pin(async move {
            let (row, checks) = definitions::revise(tx, inv.context.entity_id(), &spec)
                .await
                .map_err(CloseError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "definition": definition_json(&row),
                    "check_count": checks.len(),
                }),
                vec![bid("close_definitions", row.definition_id)],
                vec![effect(
                    effect::DEFINITION,
                    format!("close-def:{}:revise:{}", row.definition_id, row.version),
                    Some(row.book_id),
                    Some(row.definition_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

/// `close.definition.activate` / `close.definition.retire` — `entity:manage`.
pub async fn definition_transition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    definition_id: Uuid,
    to: DefinitionStatus,
    expected_version: i64,
) -> Result<Execution, CloseError> {
    require(ctx, capability::ENTITY_MANAGE)?;
    let op = match to {
        DefinitionStatus::Active => command::DEFINITION_ACTIVATE,
        DefinitionStatus::Retired => command::DEFINITION_RETIRE,
        DefinitionStatus::Draft => return Err(CloseError::forbidden("transition_to_draft")),
    };
    let env = envelope(
        ctx,
        op,
        idempotency_key,
        json!({
            "definition_id": definition_id.to_string(),
            "to": to.as_str(),
            "expected_version": expected_version,
        }),
        Some(definition_target(&definition_id)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = definitions::transition(
                tx,
                inv.context.entity_id(),
                &definition_id,
                expected_version,
                to,
            )
            .await
            .map_err(CloseError::into_command)?;
            Ok(uow::succeeded(
                json!({"definition": definition_json(&row)}),
                vec![bid("close_definitions", row.definition_id)],
                vec![effect(
                    effect::DEFINITION,
                    format!(
                        "close-def:{}:{}",
                        row.definition_id,
                        to.as_str().to_lowercase()
                    ),
                    Some(row.book_id),
                    Some(row.definition_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

// ---------------------------------------------------------------------------
// close.run.open
// ---------------------------------------------------------------------------

/// `close.run.open` — `period:close`. One OPEN run per (book, period).
pub async fn run_open(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    definition_id: Uuid,
    fiscal_period_id: Uuid,
) -> Result<Execution, CloseError> {
    require(ctx, capability::PERIOD_CLOSE)?;
    let book = require_book(ctx)?;
    let run_id = rows::run_id(&ctx.entity_id(), &book, &fiscal_period_id, idempotency_key);
    let env = envelope(
        ctx,
        command::RUN_OPEN,
        idempotency_key,
        json!({
            "definition_id": definition_id.to_string(),
            "fiscal_period_id": fiscal_period_id.to_string(),
        }),
        Some(run_target(&run_id)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let run = runs::open(
                tx,
                inv.context.entity_id(),
                inv.context
                    .book_id()
                    .ok_or_else(|| CloseError::forbidden("book_unbound").into_command())?,
                &fiscal_period_id,
                &definition_id,
                &inv.envelope.idempotency_key,
                &inv.command_id,
            )
            .await
            .map_err(CloseError::into_command)?;
            Ok(uow::succeeded(
                json!({"run": run_json(&run)}),
                vec![bid("close_runs", run.run_id)],
                vec![effect(
                    effect::RUN,
                    format!("close-run:{}:open", run.run_id),
                    Some(run.book_id),
                    Some(run.run_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

// ---------------------------------------------------------------------------
// close.readiness.evaluate
// ---------------------------------------------------------------------------

/// `close.readiness.evaluate` — `period:close`. Writes an append-only
/// snapshot + per-check results with their source-version tokens.
pub async fn readiness_evaluate(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    expected_version: i64,
) -> Result<Execution, CloseError> {
    require(ctx, capability::PERIOD_CLOSE)?;
    let env = envelope(
        ctx,
        command::READINESS_EVALUATE,
        idempotency_key,
        json!({
            "run_id": run_id.to_string(),
            "expected_version": expected_version,
        }),
        Some(run_target(&run_id)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let run = runs::lock_open_run(tx, &run_id, inv.context.entity_id())
                .await
                .map_err(CloseError::into_command)?;
            if run.row_version != expected_version {
                return Err(CloseError::version_conflict("close_runs", run_id).into_command());
            }
            let period = context::get_fiscal_period(tx, run.fiscal_period_id)
                .await
                .map_err(CloseError::from)
                .map_err(CloseError::into_command)?
                .ok_or_else(|| CloseError::dependency("fiscal_period_missing").into_command())?;
            let checks = rows::list_checks(tx, &run.definition_id, run.definition_version)
                .await
                .map_err(CloseError::into_command)?;
            if checks.is_empty() {
                return Err(CloseError::dependency("definition_checks_missing").into_command());
            }
            let scope = CheckScope {
                entity_id: inv.context.entity_id(),
                book_id: run.book_id,
                period,
                book_head: rows::book_head(tx, &run.book_id)
                    .await
                    .map_err(CloseError::into_command)?,
            };
            let (snapshot_id, outcomes) = readiness::evaluate_into_snapshot(
                tx,
                &scope,
                &run,
                &checks,
                &evaluator(&inv.context),
                &inv.command_id,
            )
            .await
            .map_err(CloseError::into_command)?;
            let blocked = outcomes
                .iter()
                .filter(|o| o.level == CheckLevel::Hard && o.verdict != Verdict::Pass)
                .map(|o| o.check_key.clone())
                .collect::<Vec<_>>();
            Ok(uow::succeeded(
                json!({
                    "snapshot_id": snapshot_id.to_string(),
                    "run_id": run_id.to_string(),
                    "book_head": scope.book_head,
                    "results": outcome_json(&outcomes),
                    "hard_blockers": blocked,
                }),
                vec![
                    bid("close_runs", run.run_id),
                    bid("close_readiness_snapshots", snapshot_id),
                ],
                vec![effect(
                    effect::SNAPSHOT,
                    format!("close-snapshot:{snapshot_id}"),
                    Some(run.book_id),
                    Some(snapshot_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

// ---------------------------------------------------------------------------
// close.evidence.attach
// ---------------------------------------------------------------------------

/// `close.evidence.attach` — `period:close`. Binds an in-scope evidence
/// object to the run (optionally to a check) + appends the P9 link edge.
pub async fn evidence_attach(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    evidence_id: Uuid,
    check_key: Option<String>,
) -> Result<Execution, CloseError> {
    require(ctx, capability::PERIOD_CLOSE)?;
    let env = envelope(
        ctx,
        command::EVIDENCE_ATTACH,
        idempotency_key,
        json!({
            "run_id": run_id.to_string(),
            "evidence_id": evidence_id.to_string(),
            "check_key": check_key,
        }),
        Some(run_target(&run_id)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let inserted = runs::attach_evidence(
                tx,
                &inv.context,
                &run_id,
                &evidence_id,
                check_key.as_deref(),
                &inv.command_id,
                &evaluator(&inv.context),
            )
            .await
            .map_err(CloseError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "run_id": run_id.to_string(),
                    "evidence_id": evidence_id.to_string(),
                    "check_key": check_key,
                    "deduplicated": !inserted,
                }),
                vec![
                    bid("close_runs", run_id),
                    bid("evidence_objects", evidence_id),
                ],
                vec![effect(
                    effect::EVIDENCE,
                    format!("close-evidence:{}:{}", run_id, evidence_id),
                    inv.context.book_id(),
                    Some(evidence_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

// ---------------------------------------------------------------------------
// close.signoff.record
// ---------------------------------------------------------------------------

/// `close.signoff.record` — `period:close`. Attests a readiness
/// snapshot; signoffs carry into the commit only when the live
/// re-evaluation under the period locks matches the attested set.
pub async fn signoff_record(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    snapshot_id: Uuid,
    role: String,
    note: Option<String>,
) -> Result<Execution, CloseError> {
    require(ctx, capability::PERIOD_CLOSE)?;
    let env = envelope(
        ctx,
        command::SIGNOFF_RECORD,
        idempotency_key,
        json!({
            "run_id": run_id.to_string(),
            "snapshot_id": snapshot_id.to_string(),
            "role": role,
            "note": note,
        }),
        Some(run_target(&run_id)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (pk, pid) = evaluator(&inv.context);
            let (signoff_id, inserted) = runs::record_signoff(
                tx,
                inv.context.entity_id(),
                &run_id,
                &snapshot_id,
                &role,
                note.as_deref(),
                &pk,
                &pid,
                &inv.command_id,
            )
            .await
            .map_err(CloseError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "signoff_id": signoff_id.to_string(),
                    "run_id": run_id.to_string(),
                    "snapshot_id": snapshot_id.to_string(),
                    "role": role,
                    "deduplicated": !inserted,
                }),
                vec![bid("close_runs", run_id), bid("close_signoffs", signoff_id)],
                vec![effect(
                    effect::SIGNOFF,
                    format!("close-signoff:{signoff_id}"),
                    inv.context.book_id(),
                    Some(signoff_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

// ---------------------------------------------------------------------------
// close.period.commit
// ---------------------------------------------------------------------------

/// `close.period.commit` — `period:close`. Re-evaluates every check
/// LIVE under the period FOR UPDATE + calendar guard (the posting/close
/// serialization point), applies the hard gate + exception policy +
/// evidence + signoff gates, then drives `transition_period`.
///
/// Denials are recorded outcomes: the failed gate's commit snapshot
/// still lands as durable evidence of what was blocked.
pub async fn period_commit(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    run_id: Uuid,
    to_state: &str,
    expected_version: i64,
    waiver_note: Option<String>,
) -> Result<Execution, CloseError> {
    require(ctx, capability::PERIOD_CLOSE)?;
    let stage = CommitStage::parse(to_state)
        .ok_or_else(|| CloseError::forbidden(format!("to_state:{to_state}")))?;
    let env = envelope(
        ctx,
        command::PERIOD_COMMIT,
        idempotency_key,
        json!({
            "run_id": run_id.to_string(),
            "to_state": to_state,
            "expected_version": expected_version,
            "waiver_note": waiver_note,
        }),
        Some(run_target(&run_id)),
        None,
    );
    let waiver = waiver_note.clone();
    let to_state_owned = stage.as_str().to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        let waiver = waiver.clone();
        let to_state = to_state_owned.clone();
        Box::pin(async move {
            let run = runs::lock_open_run(tx, &run_id, inv.context.entity_id())
                .await
                .map_err(CloseError::into_command)?;
            let decision = gate::commit_gate(
                tx,
                inv.context.entity_id(),
                run.book_id,
                &inv.command_id,
                &evaluator(&inv.context),
                &run,
                stage,
                expected_version,
                waiver.as_deref(),
            )
            .await
            .map_err(CloseError::into_command)?;

            let mut effects = vec![effect(
                effect::SNAPSHOT,
                format!("close-snapshot:{}", decision.snapshot_id),
                Some(run.book_id),
                Some(decision.snapshot_id.to_string()),
            )];
            let result = json!({
                "run_id": run_id.to_string(),
                "to_state": to_state,
                "snapshot_id": decision.snapshot_id.to_string(),
                "results": outcome_json(&decision.outcomes),
                "waived": decision.waived,
                "signoffs_carried": decision.signoffs_carried,
                "deny_reason": decision.deny_reason,
                "period_state": decision
                    .period
                    .as_ref()
                    .map(|p| p.state.as_str()),
            });
            if !decision.allowed {
                return Ok(uow::recorded(
                    OutcomeKind::Denied,
                    crate::finance::context::error::FORBIDDEN,
                    decision.deny_reason.as_deref().unwrap_or("denied"),
                    result,
                ));
            }
            effects.push(effect(
                effect::PERIOD,
                format!("close-period:{}:{}", run.fiscal_period_id, inv.command_id),
                Some(run.book_id),
                Some(run.fiscal_period_id.to_string()),
            ));
            Ok(uow::succeeded(
                result,
                vec![
                    bid("close_runs", run_id),
                    bid("fiscal_periods", run.fiscal_period_id),
                    bid("close_readiness_snapshots", decision.snapshot_id),
                ],
                effects,
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

// ---------------------------------------------------------------------------
// close.fiscal_year.open
// ---------------------------------------------------------------------------

/// How far past today the calendar may already extend before another year is
/// refused (a stuck client must not open years without bound).
const MAX_MONTHS_AHEAD: u32 = 24;

/// `close.fiscal_year.open` — `period:close`. Opens the NEXT fiscal year for the
/// bound book: it starts where the latest year ends, runs twelve months, and
/// gets twelve monthly periods named and numbered exactly as provisioning does
/// (`seq = year * 12 + month`, so a period's number never depends on the year it
/// sits in). The caller states the start date it expects; if the calendar has
/// moved (someone else opened a year) the command conflicts instead of opening
/// a second one. Nothing is posted and no existing period changes.
pub async fn fiscal_year_open(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    expected_start_date: String,
) -> Result<Execution, CloseError> {
    use chrono::{Datelike, Months, NaiveDate};
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};

    require(ctx, capability::PERIOD_CLOSE)?;
    let expected = NaiveDate::parse_from_str(expected_start_date.trim(), "%Y-%m-%d")
        .map_err(|_| CloseError::forbidden("expected_start_date_invalid"))?;
    let env = envelope(
        ctx,
        command::FISCAL_YEAR_OPEN,
        idempotency_key,
        json!({ "expected_start_date": expected.to_string() }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let book_id = inv
                .context
                .book_id()
                .ok_or_else(|| CloseError::forbidden("book_unbound").into_command())?;
            // Serialise with every other calendar writer before reading.
            context::lock_calendar_guard(tx, book_id)
                .await
                .map_err(|e| CloseError::from(e).into_command())?;
            let latest = tx
                .query_one(Statement::from_sql_and_values(
                    DatabaseBackend::Postgres,
                    "SELECT end_date::text AS end_date FROM fiscal_years \
                     WHERE book_id = $1::uuid ORDER BY end_date DESC LIMIT 1",
                    [book_id.to_string().into()],
                ))
                .await
                .map_err(|e| CloseError::from(e).into_command())?
                .ok_or_else(|| CloseError::forbidden("calendar_empty").into_command())?;
            let latest_end: String = latest
                .try_get("", "end_date")
                .map_err(|e| CloseError::from(e).into_command())?;
            let start = NaiveDate::parse_from_str(&latest_end, "%Y-%m-%d")
                .map_err(|_| CloseError::forbidden("calendar_date_invalid").into_command())?;
            if start != expected {
                return Err(CloseError::forbidden(format!("calendar_moved:{start}")).into_command());
            }
            let horizon = crate::finance::clock::today(tx, &inv.context.entity_id())
                .await?
                .checked_add_months(Months::new(MAX_MONTHS_AHEAD))
                .ok_or_else(|| CloseError::forbidden("calendar_date_invalid").into_command())?;
            if start > horizon {
                return Err(CloseError::forbidden("calendar_already_far_ahead").into_command());
            }
            let end = start
                .checked_add_months(Months::new(12))
                .ok_or_else(|| CloseError::forbidden("calendar_date_invalid").into_command())?;
            let adate = |d: NaiveDate| {
                context::AccountingDate::parse(&d.to_string())
                    .map_err(|e| CloseError::from(e).into_command())
            };
            let code = format!("FY{}", start.year());
            let year = context::create_fiscal_year(
                tx,
                &context::NewFiscalYear {
                    book_id,
                    code: code.clone(),
                    start_date: adate(start)?,
                    end_date: adate(end)?,
                },
            )
            .await
            .map_err(|e| CloseError::from(e).into_command())?;
            for offset in 0..12 {
                let period_start = start
                    .checked_add_months(Months::new(offset))
                    .ok_or_else(|| CloseError::forbidden("calendar_date_invalid").into_command())?;
                let period_end = start
                    .checked_add_months(Months::new(offset + 1))
                    .ok_or_else(|| CloseError::forbidden("calendar_date_invalid").into_command())?;
                context::create_fiscal_period(
                    tx,
                    &context::NewFiscalPeriod {
                        fiscal_year_id: year.id,
                        book_id,
                        seq: period_start.year() * 12 + period_start.month() as i32,
                        name: period_start.format("%Y-%m").to_string(),
                        start_date: adate(period_start)?,
                        end_date: adate(period_end)?,
                    },
                )
                .await
                .map_err(|e| CloseError::from(e).into_command())?;
            }
            Ok(uow::succeeded(
                json!({
                    "fiscal_year_id": year.id.to_string(),
                    "code": code,
                    "start_date": start.to_string(),
                    "end_date": end.to_string(),
                    "period_count": 12,
                }),
                vec![bid("fiscal_years", year.id)],
                vec![effect(
                    "FISCAL_YEAR",
                    format!("fiscal-year:{}", year.id),
                    Some(book_id),
                    Some(year.id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

// ---------------------------------------------------------------------------
// close.period.reopen
// ---------------------------------------------------------------------------

/// The digest a reopen approval binds — the would-be
/// `close.period.reopen` envelope with `approval_id = None`. Both the
/// approval requester and the handler compute it through this helper —
/// identical bytes or no binding.
pub fn reopen_bound_digest(
    ctx: &ResolvedExecutionContext,
    fiscal_period_id: &Uuid,
    reason: &str,
    expected_version: i64,
) -> String {
    let env = envelope(
        ctx,
        command::PERIOD_REOPEN,
        "",
        json!({
            "fiscal_period_id": fiscal_period_id.to_string(),
            "reason": reason,
            "expected_version": expected_version,
        }),
        Some(period_target(fiscal_period_id)),
        None,
    );
    env.payload_digest()
}

/// Longest reopen reason, matching `reopen::reopen`.
const MAX_REOPEN_REASON_BYTES: usize = 512;
/// How long a requested reopen approval stays decidable.
const REOPEN_APPROVAL_TTL_SECS: i64 = 24 * 3600;

/// `close.period.request_reopen` — `period:reopen`. Opens the approval that
/// `close.period.reopen` later verifies. A client cannot compute the bound
/// digest (it covers server-side envelope fields), so the server does, in one
/// unit of work: lock the period, read its version, derive the digest through
/// [`reopen_bound_digest`] (identical bytes on both sides), and request a
/// PENDING approval bound to it.
///
/// Approval is by anyone holding `period:reopen`, one decision, with the
/// requester-not-approver rule. In a workspace with a single eligible person
/// the sole-approver waiver lets that person decide their own request; with
/// several people someone else must decide. The result carries the
/// `expected_version` and the verbatim `reason`, which the later reopen must
/// repeat unchanged (both are inside the digest). A period whose version moves
/// before reopening invalidates the approval; request again with a higher
/// `request_nonce`.
pub async fn period_request_reopen(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    fiscal_period_id: Uuid,
    reason: String,
    request_nonce: i64,
) -> Result<Execution, CloseError> {
    require(ctx, capability::PERIOD_REOPEN)?;
    if reason.trim().is_empty() {
        return Err(CloseError::forbidden("reason_required"));
    }
    if reason.len() > MAX_REOPEN_REASON_BYTES {
        return Err(CloseError::forbidden("reason_too_long"));
    }
    if request_nonce < 1 {
        return Err(CloseError::forbidden("request_nonce_invalid"));
    }
    let env = envelope(
        ctx,
        command::PERIOD_REQUEST_REOPEN,
        idempotency_key,
        json!({
            "fiscal_period_id": fiscal_period_id.to_string(),
            "reason": reason,
            "request_nonce": request_nonce,
        }),
        Some(period_target(&fiscal_period_id)),
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            if rows::lock_period_row(tx, &fiscal_period_id)
                .await
                .map_err(CloseError::into_command)?
                .is_none()
            {
                return Err(
                    CloseError::not_found("fiscal_periods", fiscal_period_id).into_command()
                );
            }
            let period = context::get_fiscal_period(tx, fiscal_period_id)
                .await
                .map_err(CloseError::from)
                .map_err(CloseError::into_command)?
                .ok_or_else(|| {
                    CloseError::not_found("fiscal_periods", fiscal_period_id).into_command()
                })?;
            let book_id = inv
                .context
                .book_id()
                .ok_or_else(|| CloseError::forbidden("book_unbound").into_command())?;
            if book_id != period.book_id {
                return Err(CloseError::forbidden("period_scope").into_command());
            }
            // Only a CLOSED period can be reopened (LOCKED is final), so say
            // so now instead of after an approver has spent their decision.
            if period.state.as_str() != "CLOSED" {
                return Err(CloseError::forbidden(format!(
                    "period_not_closed:{}",
                    period.state.as_str()
                ))
                .into_command());
            }
            let expected_version = i64::from(period.version);
            let bound =
                reopen_bound_digest(&inv.context, &fiscal_period_id, &reason, expected_version);
            let requested = crate::finance::workflow::approval::request(
                tx,
                &inv.context,
                &crate::finance::workflow::types::NewApproval {
                    operation: command::PERIOD_REOPEN.to_string(),
                    contract_version: 1,
                    bound_digest: bound.clone(),
                    source_kind: Some("fiscal_periods".to_string()),
                    source_id: Some(fiscal_period_id.to_string()),
                    source_version: Some(expected_version),
                    amount: None,
                    currency: None,
                    beneficiary_id: None,
                    beneficiary_revision: None,
                    policy_versions: json!({}),
                    approver_spec: json!({
                        "kind": "capability",
                        "capability": capability::PERIOD_REOPEN,
                        "quorum": 1,
                        "sod": "requester_neq_approver",
                    }),
                    ttl_secs: Some(REOPEN_APPROVAL_TTL_SECS),
                    impact_preview: json!({
                        "action": "reopen_period",
                        "period_id": fiscal_period_id.to_string(),
                        "period_name": period.name,
                        "start_date": period.start_date.to_string(),
                        "end_date": period.end_date.to_string(),
                        "reason": reason,
                        "effect": "Postings into this period become possible again. \
                                   Close sign-offs and readiness snapshots for it are invalidated.",
                    }),
                    proposal_ref: None,
                    request_nonce,
                    create_work_item: false,
                    book_id: Some(book_id),
                },
            )
            .await
            .map_err(|e| CloseError::from(e).into_command())?;
            let approval_id = requested.approval.approval_id;
            Ok(uow::succeeded(
                json!({
                    "approval_id": approval_id.to_string(),
                    "approval_state": requested.approval.state.as_str(),
                    "deduplicated": requested.deduplicated,
                    "fiscal_period_id": fiscal_period_id.to_string(),
                    "expected_version": expected_version,
                    "reason": reason,
                    "bound_digest": bound,
                    "expires_at": requested.approval.expires_at.map(|t| t.to_rfc3339()),
                }),
                vec![bid("approvals", approval_id)],
                vec![effect(
                    crate::finance::workflow::service::EFFECT_APPROVAL,
                    format!("approval:{approval_id}"),
                    Some(book_id),
                    Some(approval_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

/// `close.period.reopen` — `period:reopen` + bound P10 approval.
/// Reopens through `context::reopen_period`, records the invalidation
/// ledger (readiness snapshots, intersecting temporal manifests, the
/// period mark), bumps the reopen epoch, and consumes the approval
/// last.
pub async fn period_reopen(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    fiscal_period_id: Uuid,
    reason: String,
    expected_version: i64,
    approval_id: Uuid,
) -> Result<Execution, CloseError> {
    require(ctx, capability::PERIOD_REOPEN)?;
    let bound = reopen_bound_digest(ctx, &fiscal_period_id, &reason, expected_version);
    let env = envelope(
        ctx,
        command::PERIOD_REOPEN,
        idempotency_key,
        json!({
            "fiscal_period_id": fiscal_period_id.to_string(),
            "reason": reason,
            "expected_version": expected_version,
            "approval_id": approval_id.to_string(),
        }),
        Some(period_target(&fiscal_period_id)),
        Some(approval_id),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            // Lock the period row and read the observed version under
            // the lock BEFORE the approval check — the bound
            // source_version must equal what this tx sees.
            if rows::lock_period_row(tx, &fiscal_period_id)
                .await
                .map_err(CloseError::into_command)?
                .is_none()
            {
                return Err(
                    CloseError::not_found("fiscal_periods", fiscal_period_id).into_command()
                );
            }
            let period = context::get_fiscal_period(tx, fiscal_period_id)
                .await
                .map_err(CloseError::from)
                .map_err(CloseError::into_command)?
                .ok_or_else(|| {
                    CloseError::not_found("fiscal_periods", fiscal_period_id).into_command()
                })?;
            if inv.context.book_id() != Some(period.book_id) {
                return Err(CloseError::forbidden("period_scope").into_command());
            }
            let expected_version_i32 = i32::try_from(expected_version)
                .map_err(|_| CloseError::forbidden("version_bound").into_command())?;
            let approval = reopen::verify_reopen_binding(
                tx,
                &inv.context,
                &inv,
                &approval_id,
                &bound,
                period.version as i64,
            )
            .await
            .map_err(CloseError::into_command)?;

            let outcome = reopen::reopen(
                tx,
                inv.context.entity_id(),
                inv.context
                    .book_id()
                    .ok_or_else(|| CloseError::forbidden("book_unbound").into_command())?,
                &fiscal_period_id,
                &inv.command_id,
                &reason,
                expected_version_i32,
            )
            .await
            .map_err(CloseError::into_command)?;

            // Authority consumed LAST — after every gate passed.
            crate::finance::workflow::approval::consume_binding(tx, &inv.context, &inv, &approval)
                .await
                .map_err(CloseError::from)
                .map_err(CloseError::into_command)?;

            let result = json!({
                "fiscal_period_id": fiscal_period_id.to_string(),
                "state": outcome.period.state.as_str(),
                "version": outcome.period.version,
                "reopen_epoch": outcome.reopen_epoch,
                "invalidations": outcome.invalidations.iter().map(|(k, s)| json!({
                    "subject_kind": k, "subject_id": s,
                })).collect::<Vec<_>>(),
                "run_id": outcome.run_id.map(|u| u.to_string()),
            });
            let mut effects = outcome
                .invalidations
                .iter()
                .map(|(k, s)| {
                    effect(
                        effect::INVALIDATION,
                        format!("close-invalidation:{k}:{s}"),
                        inv.context.book_id(),
                        Some(s.clone()),
                    )
                })
                .collect::<Vec<_>>();
            effects.push(effect(
                effect::PERIOD,
                format!("close-period:{}:reopen", fiscal_period_id),
                inv.context.book_id(),
                Some(fiscal_period_id.to_string()),
            ));
            Ok(uow::succeeded(
                result,
                vec![
                    bid("fiscal_periods", fiscal_period_id),
                    bid("approvals", approval.approval_id),
                ],
                effects,
            ))
        })
    })
    .await
    .map_err(CloseError::from)
}

// ---------------------------------------------------------------------------
// reads — `period:close` capability
// ---------------------------------------------------------------------------

/// `close.definition.get` — a definition + its current check set.
pub async fn definition_get(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    definition_id: Uuid,
) -> Result<Option<serde_json::Value>, CloseError> {
    require(ctx, capability::PERIOD_CLOSE)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(def) = rows::get_definition(tx, &definition_id).await? else {
                return Ok(None);
            };
            if def.entity_id != entity_id {
                return Ok(None);
            }
            let checks = rows::list_checks(tx, &definition_id, def.version).await?;
            Ok(Some(json!({
                "definition": definition_json(&def),
                "checks": checks.iter().map(|c| json!({
                    "check_key": c.check_key,
                    "ordinal": c.ordinal,
                    "kind": c.kind.as_str(),
                    "level": c.level.as_str(),
                    "params": c.params,
                    "evidence_required": c.evidence_required,
                    "waivable": c.waivable,
                })).collect::<Vec<_>>(),
            })))
        })
    })
    .await
}

/// `close.definitions.list` — all definitions on the context book.
pub async fn definitions_list(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Vec<serde_json::Value>, CloseError> {
    require(ctx, capability::PERIOD_CLOSE)?;
    let entity_id = ctx.entity_id();
    let book = require_book(ctx)?;
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let defs = rows::list_definitions(tx, &entity_id, &book).await?;
            Ok(defs.iter().map(definition_json).collect())
        })
    })
    .await
}

/// `close.run.get` — the run + its latest readiness snapshot +
/// effective results (staleness-derived) + signoffs + evidence.
pub async fn run_get(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
) -> Result<Option<serde_json::Value>, CloseError> {
    require(ctx, capability::PERIOD_CLOSE)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(run) = rows::get_run(tx, &run_id).await? else {
                return Ok(None);
            };
            if run.entity_id != entity_id {
                return Ok(None);
            }
            let period = context::get_fiscal_period(tx, run.fiscal_period_id)
                .await
                .map_err(CloseError::from)?;
            let checks = rows::list_checks(tx, &run.definition_id, run.definition_version).await?;
            let snapshots = rows::snapshots_for_run(tx, &run_id).await?;
            let latest = snapshots.first();
            let effective = match latest {
                Some(snap) => {
                    let scope = CheckScope {
                        entity_id: run.entity_id,
                        book_id: run.book_id,
                        period: period
                            .clone()
                            .ok_or_else(|| CloseError::dependency("fiscal_period_missing"))?,
                        book_head: rows::book_head(tx, &run.book_id).await?,
                    };
                    readiness::effective_results(tx, &scope, &snap.snapshot_id, &checks)
                        .await?
                        .iter()
                        .map(|e| {
                            json!({
                                "check_key": e.result.check_key,
                                "kind": e.result.kind.as_str(),
                                "level": e.result.level.as_str(),
                                "verdict": e.result.verdict.as_str(),
                                "effective_verdict": e.effective.as_str(),
                                "source_version": e.result.source_version,
                                "live_source_version": e.live_source_version,
                                "detail": e.result.detail,
                            })
                        })
                        .collect::<Vec<_>>()
                }
                None => vec![],
            };
            let signoffs = rows::signoffs_for_run(tx, &run_id).await?;
            let evidence = rows::evidence_for_run(tx, &run_id).await?;
            Ok(Some(json!({
                "run": run_json(&run),
                "period_state": period.map(|p| p.state.as_str().to_string()),
                "snapshots": snapshots.iter().map(|s| json!({
                    "snapshot_id": s.snapshot_id.to_string(),
                    "definition_version": s.definition_version,
                    "book_head": s.book_head,
                    "for_commit": s.for_commit,
                    "evaluated_at": s.evaluated_at,
                })).collect::<Vec<_>>(),
                "effective_results": effective,
                "signoffs": signoffs.iter().map(|(sid, role, pk, pid)| json!({
                    "snapshot_id": sid.to_string(),
                    "role": role,
                    "principal_kind": pk,
                    "principal_id": pid,
                })).collect::<Vec<_>>(),
                "evidence": evidence.iter().map(|(eid, ck)| json!({
                    "evidence_id": eid.to_string(),
                    "check_key": ck,
                })).collect::<Vec<_>>(),
            })))
        })
    })
    .await
}

/// `close.readiness.get` — the latest snapshot's effective verdict set.
pub async fn readiness_get(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    run_id: Uuid,
) -> Result<Option<serde_json::Value>, CloseError> {
    let run_view = run_get(registry, ctx, run_id).await?;
    Ok(run_view.map(|v| {
        json!({
            "run_id": v.get("run").and_then(|r| r.get("run_id")).cloned(),
            "status": v.get("run").and_then(|r| r.get("status")).cloned(),
            "latest_snapshot": v.get("snapshots")
                .and_then(|s| s.as_array())
                .and_then(|a| a.first())
                .cloned(),
            "effective_results": v.get("effective_results").cloned(),
        })
    }))
}

/// `close.period.status` — period state + epochs + open run +
/// invalidations for a (book, period).
pub async fn period_status(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    fiscal_period_id: Uuid,
) -> Result<Option<serde_json::Value>, CloseError> {
    require(ctx, capability::PERIOD_CLOSE)?;
    let book = require_book(ctx)?;
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let Some(period) = context::get_fiscal_period(tx, fiscal_period_id)
                .await
                .map_err(CloseError::from)?
            else {
                return Ok(None);
            };
            if period.book_id != book {
                return Ok(None);
            }
            let (close_epoch, reopen_epoch) = rows::get_epoch(tx, &book, &fiscal_period_id).await?;
            let open = rows::open_run_for_period(tx, &book, &fiscal_period_id).await?;
            let invalidations = rows::invalidations_for_period(tx, &fiscal_period_id).await?;
            Ok(Some(json!({
                "fiscal_period_id": fiscal_period_id.to_string(),
                "state": period.state.as_str(),
                "version": period.version,
                "close_epoch": close_epoch,
                "reopen_epoch": reopen_epoch,
                "open_run_id": open.map(|r| r.run_id.to_string()),
                "invalidations": invalidations.iter().map(|(iid, k, s, _)| json!({
                    "invalidation_id": iid,
                    "subject_kind": k,
                    "subject_id": s,
                })).collect::<Vec<_>>(),
            })))
        })
    })
    .await
}

/// Public alias of `AccountingDate` for callers building reopen/commit
/// payloads (kept for contract symmetry with sibling lanes).
pub type CloseDate = AccountingDate;
