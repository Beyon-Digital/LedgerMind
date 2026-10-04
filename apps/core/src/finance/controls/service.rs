//! The `controls.*` command surface over `uow::execute` plus the
//! capability-gated read surface (`audit:read`).
//!
//! Capability mapping (the fixed §8.1 vocabulary):
//! - `controls.seed` / `controls.definitions.register` /
//!   `controls.evaluate` / `controls.alerts.acknowledge` → `policy:manage`
//! - reads (`health`, `list_findings`, `get_finding`, `list_evaluations`,
//!   `list_definitions`) → `audit:read`
//!
//! No autonomous financial effects: every command writes only the
//! control registry + findings + WorkItems — never postings, payments,
//! or period state (§15.1 / §25).

use chrono::Utc;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability, open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::definitions;
use super::error::ControlError;
use super::evaluate;
use super::findings;
use super::health;
use super::rowutil::stmt;
use super::types::*;

/// The typed command/read specs — callers hold `controls::service::*`.
pub use super::types::{AcknowledgeSpec, EvaluateSpec, FindingQuery, PolicyInput, RegisterSpec};

const EFFECT_EVALUATION: &str = "CONTROL_EVALUATION";
const EFFECT_FINDING: &str = "CONTROL_FINDING";
const EFFECT_DEFINITION: &str = "CONTROL_DEFINITION";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ControlError> {
    if !ctx.has_capability(cap) {
        return Err(ControlError::forbidden(format!("capability:{cap}")));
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

// ---------------------------------------------------------------------------
// payload codec — typed specs in, JSON payload out (the envelope digest
// binds the payload; re-registration is replay-safe so the same payload
// under the same idempotency key replays).
// ---------------------------------------------------------------------------

fn register_payload(s: &RegisterSpec) -> Value {
    json!({
        "control_key": s.control_key,
        "name": s.name,
        "source_kind": s.source_kind.as_str(),
        "severity": s.severity.as_str(),
        "owner": s.owner,
        "queue": s.queue,
        "required": s.required,
        "enabled": s.enabled,
        "description": s.description,
        "policy": {
            "effective_from": s.policy.effective_from.to_string(),
            "params": s.policy.params,
        },
    })
}

fn evaluate_payload(s: &EvaluateSpec) -> Value {
    json!({
        "control_key": s.control_key,
        "evaluated_at": s.evaluated_at.map(|t| t.to_rfc3339()),
    })
}

fn ack_payload(s: &AcknowledgeSpec) -> Value {
    json!({
        "finding_id": s.finding_id.to_string(),
        "note": s.note,
        "snooze_secs": s.snooze_secs,
    })
}

fn eval_view(control_key: &str, e: &EvaluationRow) -> Value {
    json!({
        "evaluation_id": e.evaluation_id.to_string(),
        "control_id": e.control_id.to_string(),
        "control_key": control_key,
        "control_version": e.control_version,
        "policy_id": e.policy_id.map(|u| u.to_string()),
        "policy_revision": e.policy_revision,
        "verdict": e.verdict.as_str(),
        "reason_code": e.reason_code,
        "evaluated_at": e.evaluated_at.to_rfc3339(),
        "source_watermark": e.source_watermark.map(|t| t.to_rfc3339()),
        "source_lag_secs": e.source_lag_secs,
        "subject_count": e.subject_count,
        "open_findings": e.open_findings,
        "resolved_findings": e.resolved_findings,
        "inputs": e.inputs,
    })
}

fn finding_view(f: &FindingRow, control_key: &str) -> Value {
    json!({
        "finding_id": f.finding_id.to_string(),
        "control_key": control_key,
        "dedupe_key": f.dedupe_key,
        "subject_kind": f.subject_kind,
        "subject_id": f.subject_id,
        "state": f.state.as_str(),
        "finding_version": f.finding_version,
        "metric": f.metric,
        "work_item_id": f.work_item_id.map(|u| u.to_string()),
        "opened_at": f.opened_at.to_rfc3339(),
        "acked_by": f.acked_by,
        "acked_at": f.acked_at.map(|t| t.to_rfc3339()),
        "ack_note": f.ack_note,
        "resolved_at": f.resolved_at.map(|t| t.to_rfc3339()),
    })
}

#[allow(dead_code)]
fn definition_json(d: &DefinitionView) -> Value {
    json!({
        "control_id": d.control_id.to_string(),
        "control_key": d.control_key,
        "name": d.name,
        "source_kind": d.source_kind,
        "severity": d.severity,
        "owner": d.owner,
        "queue": d.queue,
        "enabled": d.enabled,
        "required": d.required,
        "description": d.description,
        "version": d.version,
        "policy_revision": d.policy_revision,
        "policy_effective_from": d.policy_effective_from.map(|dt| dt.to_string()),
        "policy_params": d.policy_params,
    })
}

// ---------------------------------------------------------------------------
// controls.seed
// ---------------------------------------------------------------------------

/// `controls.seed` — upsert the eight §15.1 built-in controls for the
/// entity. `policy:manage`.
pub async fn seed_defaults(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
) -> Result<Execution, ControlError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(ctx, command::SEED, idempotency_key, json!({}));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let seeded = definitions::seed_defaults(tx, &inv.context, &inv)
                .await
                .map_err(ControlError::into_command)?;
            let bids = seeded
                .iter()
                .map(|(d, _)| bid(EFFECT_DEFINITION, d.control_id))
                .collect();
            let effects = seeded
                .iter()
                .enumerate()
                .map(|(i, (d, _))| {
                    effect(
                        EFFECT_DEFINITION,
                        format!("control:{i}"),
                        Some(d.control_id.to_string()),
                    )
                })
                .collect();
            Ok(uow::succeeded(
                json!({ "seeded": seeded.len(),
                        "controls": seeded.iter().map(|(d, p)| json!({
                            "control_key": d.control_key,
                            "version": d.version,
                            "policy_revision": p.revision,
                        })).collect::<Vec<Value>>() }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ControlError::from)
}

// ---------------------------------------------------------------------------
// controls.definitions.register
// ---------------------------------------------------------------------------

/// `controls.definitions.register` — upsert one versioned control +
/// append a threshold policy revision. `policy:manage`.
pub async fn register_definition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RegisterSpec,
) -> Result<Execution, ControlError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::DEFINITIONS_REGISTER,
        idempotency_key,
        register_payload(&spec),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (def, policy, changed) = definitions::register(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ControlError::into_command)?;
            Ok(uow::succeeded(
                json!({
                    "control_id": def.control_id.to_string(),
                    "control_key": def.control_key,
                    "version": def.version,
                    "policy_id": policy.policy_id.to_string(),
                    "policy_revision": policy.revision,
                    "effective_from": policy.effective_from.to_string(),
                    "changed": changed,
                }),
                vec![bid(EFFECT_DEFINITION, def.control_id)],
                vec![effect(
                    EFFECT_DEFINITION,
                    "control:0".into(),
                    Some(def.control_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ControlError::from)
}

// ---------------------------------------------------------------------------
// controls.evaluate
// ---------------------------------------------------------------------------

/// `controls.evaluate` — run one control (or every enabled control) at a
/// deterministic cutoff; materialize findings + WorkItems; resolve
/// findings whose anomaly is absent from the fresh source read.
/// `policy:manage`.
pub async fn evaluate(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: EvaluateSpec,
) -> Result<Execution, ControlError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::EVALUATE,
        idempotency_key,
        evaluate_payload(&spec),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let defs = match &spec.control_key {
                Some(key) => {
                    let def = definitions::get_definition(tx, entity_id, key)
                        .await
                        .map_err(ControlError::into_command)?
                        .ok_or_else(|| {
                            ControlError::not_found("control_definitions", key).into_command()
                        })?;
                    if !def.enabled {
                        return Err(ControlError::forbidden(format!(
                            "control_disabled:{}",
                            def.control_key
                        ))
                        .into_command());
                    }
                    vec![def]
                }
                None => definitions::list_definitions_tx(tx, entity_id)
                    .await
                    .map_err(ControlError::into_command)?
                    .into_iter()
                    .filter(|d| d.enabled)
                    .collect(),
            };
            let evaluated_at = spec.evaluated_at.unwrap_or_else(Utc::now);
            let evals = evaluate::evaluate(tx, &inv.context, &inv, &defs, evaluated_at)
                .await
                .map_err(ControlError::into_command)?;

            let mut bids = Vec::new();
            let mut effects = Vec::new();
            for (i, (_, e)) in evals.iter().enumerate() {
                bids.push(bid(EFFECT_EVALUATION, e.evaluation_id));
                effects.push(effect(
                    EFFECT_EVALUATION,
                    format!("evaluation:{i}"),
                    Some(e.evaluation_id.to_string()),
                ));
            }
            Ok(uow::succeeded(
                json!({
                    "evaluated_at": evaluated_at.to_rfc3339(),
                    "evaluations": evals.iter().map(|(k, e)| eval_view(k, e))
                        .collect::<Vec<Value>>(),
                }),
                bids,
                effects,
            ))
        })
    })
    .await
    .map_err(ControlError::from)
}

// ---------------------------------------------------------------------------
// controls.alerts.acknowledge
// ---------------------------------------------------------------------------

/// `controls.alerts.acknowledge` — mark a finding ACKED (attribution +
/// note); optionally snooze its WorkItem. NEVER resolves — the finding
/// stays live until fresh source evidence clears it. `policy:manage`.
pub async fn acknowledge_alert(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AcknowledgeSpec,
) -> Result<Execution, ControlError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        command::ALERTS_ACKNOWLEDGE,
        idempotency_key,
        ack_payload(&spec),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.context.entity_id();
            let acked_by = inv.context.principal().id().to_string();
            let finding = findings::acknowledge(
                tx,
                entity_id,
                spec.finding_id,
                &acked_by,
                spec.note.as_deref(),
            )
            .await
            .map_err(ControlError::into_command)?;

            // Optional operator snooze on the materialized work item —
            // bookkeeping only; resolution stays evidence-driven.
            if spec.snooze_secs > 0 {
                if let Some(wi) = finding.work_item_id {
                    tx.execute(stmt(
                        "UPDATE work_items SET status = 'SNOOZED', \
                         snoozed_until = NOW() + ($2::bigint * interval '1 second'), \
                         updated_at = NOW(), row_version = row_version + 1 \
                         WHERE work_item_id = $1::uuid \
                           AND status::text IN ('OPEN','IN_PROGRESS','SNOOZED')",
                        vec![wi.to_string().into(), spec.snooze_secs.into()],
                    ))
                    .await
                    .map_err(|e| ControlError::storage(e).into_command())?;
                }
            }

            let mut bids = vec![bid(EFFECT_FINDING, finding.finding_id)];
            if let Some(wi) = finding.work_item_id {
                bids.push(bid("WORK_ITEM", wi));
            }
            Ok(uow::succeeded(
                json!({
                    "finding_id": finding.finding_id.to_string(),
                    "state": finding.state.as_str(),
                    // Honesty surface: ack is bookkeeping, never a repair.
                    "resolved": false,
                    "anomaly_active": true,
                }),
                bids,
                vec![effect(
                    EFFECT_FINDING,
                    "finding:0".into(),
                    Some(finding.finding_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ControlError::from)
}

// ---------------------------------------------------------------------------
// reads — audit:read
// ---------------------------------------------------------------------------

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, ControlError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, ControlError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned)
                .await
                .map_err(ControlError::from)?;
            f(tx).await
        })
    })
    .await
}

/// The entity's controls health report (`audit:read`).
pub async fn health(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<ControlHealth, ControlError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { health::health(tx, entity_id).await })
    })
    .await
}

/// Findings matching the query (`audit:read`) — rendered views.
pub async fn list_findings(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    query: FindingQuery,
) -> Result<Vec<Value>, ControlError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let defs = definitions::list_definitions_tx(tx, entity_id).await?;
            let key_for = |cid: &Uuid| {
                defs.iter()
                    .find(|d| &d.control_id == cid)
                    .map(|d| d.control_key.clone())
                    .unwrap_or_default()
            };
            let rows = health::list_findings(tx, entity_id, &query).await?;
            Ok(rows
                .iter()
                .map(|f| finding_view(f, &key_for(&f.control_id)))
                .collect())
        })
    })
    .await
}

/// One finding (`audit:read`).
pub async fn get_finding(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    finding_id: Uuid,
) -> Result<Value, ControlError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let f = health::get_finding(tx, entity_id, finding_id)
                .await?
                .ok_or_else(|| ControlError::not_found("control_findings", finding_id))?;
            let key = defs_key(tx, entity_id, f.control_id).await?;
            Ok(finding_view(&f, &key))
        })
    })
    .await
}

async fn defs_key(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    control_id: Uuid,
) -> Result<String, ControlError> {
    let defs = definitions::list_definitions_tx(tx, entity_id).await?;
    defs.iter()
        .find(|d| d.control_id == control_id)
        .map(|d| d.control_key.clone())
        .ok_or_else(|| ControlError::dependency("control_key_resolve"))
}

/// Evaluation history (`audit:read`) — newest first.
pub async fn list_evaluations(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    control_key: Option<String>,
    limit: i64,
) -> Result<Vec<Value>, ControlError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let rows = health::evaluations(tx, entity_id, control_key.as_deref(), limit).await?;
            Ok(rows.iter().map(|(k, e)| eval_view(k, e)).collect())
        })
    })
    .await
}

/// The control registry (`audit:read`).
pub async fn list_definitions(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Vec<DefinitionView>, ControlError> {
    require(ctx, capability::AUDIT_READ)?;
    let entity_id = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { health::list_definitions(tx, entity_id).await })
    })
    .await
}
