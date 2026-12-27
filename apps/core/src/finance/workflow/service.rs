//! Service entrypoints — the lane's public write/read API.
//!
//! Every write runs inside `uow::execute` as a typed `workflow.*` command:
//! the receipt is the idempotency record, effects mark the produced rows,
//! and stale-bound executions record a terminal DENIED outcome (the
//! approval/preview mark commits with the denial, atomically). Preview is
//! a *read* of domain state that persists its artifact — it is a command.
//! Reads run through `with_tenant_connection` + `verify_execution_binding`.
//!
//! Domain lanes (P11+) call the tx-level functions on `approval`,
//! `workitem`, `preview`, `policy` directly inside their own handlers —
//! this service is the reference wiring.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::error::WorkflowError;
use super::types::*;
use super::{approval, policy, preview, workitem};
use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    open_routing_target, verify_execution_binding, ResolvedExecutionContext,
};
use crate::finance::commands::digest::PayloadView;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{BusinessId, NewEffect};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::commands::OutcomeKind;
use crate::finance::context::error as vocab;
use crate::finance::jobs;

// ---------------------------------------------------------------------------
// Operation names (§6.3 contract tokens)
// ---------------------------------------------------------------------------

pub const OP_POLICY_UPSERT: &str = "workflow.policy.upsert_set";
pub const OP_POLICY_ACTIVATE: &str = "workflow.policy.activate";
pub const OP_POLICY_EVALUATE: &str = "workflow.policy.evaluate";
pub const OP_APPROVAL_REQUEST: &str = "workflow.approval.request";
pub const OP_APPROVAL_DECIDE: &str = "workflow.approval.decide";
pub const OP_APPROVAL_REVOKE: &str = "workflow.approval.revoke";
pub const OP_APPROVALS_EXPIRE: &str = "workflow.approvals.expire_overdue";
pub const OP_WORKITEM_CREATE: &str = "workflow.workitem.create";
pub const OP_WORKITEM_CLAIM: &str = "workflow.workitem.claim";
pub const OP_WORKITEM_CLAIM_NEXT: &str = "workflow.workitem.claim_next";
pub const OP_WORKITEM_TRANSITION: &str = "workflow.workitem.transition";
pub const OP_WORKITEMS_SYNC_DEAD: &str = "workflow.workitems.sync_dead_letters";
pub const OP_DEAD_LETTER_RESOLVE: &str = "workflow.dead_letter.resolve";
pub const OP_PREVIEW_CREATE: &str = "workflow.preview.create";
pub const OP_PREVIEWS_EXPIRE: &str = "workflow.previews.expire_overdue";
pub const OP_EXECUTE: &str = "workflow.execute";

/// The refusal reason for approving a held AI approval over the API.
pub const AI_WRITE_HAS_NO_EXECUTOR: &str = "ai_write_has_no_executor";

pub const EFFECT_POLICY_SET: &str = "POLICY_SET";
pub const EFFECT_POLICY_DECISION: &str = "POLICY_DECISION";
pub const EFFECT_APPROVAL: &str = "APPROVAL";
pub const EFFECT_APPROVAL_STEP: &str = "APPROVAL_STEP";
pub const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
pub const EFFECT_ACTION_PREVIEW: &str = "ACTION_PREVIEW";

pub(super) fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
    approval_id: Option<Uuid>,
    policy_revision: Option<String>,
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
        approval_id,
        policy_revision,
        claim_id: None,
        posting: None,
    }
}

pub(super) fn effect(
    kind: &str,
    key: String,
    book: Option<Uuid>,
    result_ref: Option<String>,
) -> NewEffect {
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

pub(super) fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn opt_s(v: Option<String>) -> serde_json::Value {
    v.map(serde_json::Value::String)
        .unwrap_or(serde_json::Value::Null)
}

fn opt_uuid_v(v: Option<Uuid>) -> serde_json::Value {
    v.map(|u| serde_json::Value::String(u.to_string()))
        .unwrap_or(serde_json::Value::Null)
}

async fn with_tenant_tx<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, WorkflowError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, WorkflowError>> + Send + 'c>,
        >,
{
    let target: Target = open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            verify_execution_binding(tx, &owned).await?;
            f(tx).await
        })
    })
    .await
}

/// The bound intent digest — canonical payload digest of the would-be
/// command's material with the approval pointer normalized to `None`
/// (both the approval request and the preview bind that same material;
/// the consuming command's own envelope digest separately covers it).
fn intent_digest(
    ctx: &ResolvedExecutionContext,
    intent: &serde_json::Value,
) -> Result<String, WorkflowError> {
    let command_type = intent
        .get("command_type")
        .and_then(|v| v.as_str())
        .ok_or_else(|| WorkflowError::forbidden("intent_command_type_missing"))?;
    let contract_version = intent
        .get("contract_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(1) as u32;
    let entity = ctx.entity_id();
    if let Some(e) = intent.get("entity_id").and_then(|v| v.as_str()) {
        if e != entity.to_string() {
            return Err(WorkflowError::forbidden("intent_entity_mismatch"));
        }
    }
    let book = intent
        .get("book_id")
        .and_then(|v| v.as_str())
        .map(Uuid::parse_str)
        .transpose()
        .map_err(|_| WorkflowError::forbidden("intent_book_invalid"))?;
    if book != ctx.book_id() {
        return Err(WorkflowError::forbidden("intent_book_mismatch"));
    }
    let target = intent.get("target");
    let source_refs = intent
        .get("source_refs")
        .cloned()
        .unwrap_or(serde_json::Value::Array(vec![]));
    let policy_revision = intent
        .get("policy_revision")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let payload = intent
        .get("payload")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let view = PayloadView {
        command_type,
        contract_version,
        entity_id: &entity,
        book_id: book.as_ref(),
        target,
        source_refs: &source_refs,
        approval_id: None,
        policy_revision: policy_revision.as_deref(),
        payload: &payload,
    };
    Ok(super::digest::intent_digest(&view))
}

fn map_bind_err(err: WorkflowError) -> CommandError {
    CommandError::new(err.code(), err.reason(), err.next_action())
}

// ---------------------------------------------------------------------------
// Policy commands
// ---------------------------------------------------------------------------

/// `workflow.policy.upsert_set` — create a new revision (+ its rules),
/// optionally activating it in the same UoW.
pub async fn upsert_policy_set(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: NewPolicySet,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "name": input.name,
        "activate": input.activate,
        "default_effect": input.default_effect.as_str(),
        "rule_count": input.rules.len(),
    });
    let env = envelope(
        ctx,
        OP_POLICY_UPSERT,
        idempotency_key,
        echo,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let set = policy::upsert_set(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "policy_set_id": set.policy_set_id.to_string(),
                "name": set.name,
                "revision": set.revision,
                "status": set.status.as_str(),
                "policy_revision": policy::revision_token(&set),
            });
            Ok(uow::succeeded(
                result,
                vec![bid("policy_sets", set.policy_set_id)],
                vec![effect(
                    EFFECT_POLICY_SET,
                    format!("policy-set:{}", set.policy_set_id),
                    None,
                    Some(set.policy_set_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `workflow.policy.activate` — retire the active revision, activate
/// another (DRAFT only — RETIRED revisions stay retired).
pub async fn activate_policy_set(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    name: &str,
    revision: i32,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({ "name": name, "revision": revision });
    let env = envelope(
        ctx,
        OP_POLICY_ACTIVATE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "policy_sets".to_string(),
            resource_id: format!("{name}@{revision}"),
            expected_version: None,
        }),
        None,
        None,
    );
    let name = name.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let set = policy::activate(tx, &inv.context, &name, revision)
                .await
                .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "policy_set_id": set.policy_set_id.to_string(),
                "name": set.name,
                "revision": set.revision,
                "status": set.status.as_str(),
            });
            Ok(uow::succeeded(
                result,
                vec![bid("policy_sets", set.policy_set_id)],
                vec![],
            ))
        })
    })
    .await
}

/// `workflow.policy.evaluate` — evaluate + record the decision inside the
/// command UoW (the decision row is itself the durable artifact).
pub async fn evaluate_policy(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    set_name: &str,
    input: PolicyInput,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "set_name": set_name,
        "command_type": input.command_type,
        "payload_digest": input.payload_digest,
        "facts": input.facts,
    });
    let env = envelope(
        ctx,
        OP_POLICY_EVALUATE,
        idempotency_key,
        echo,
        None,
        None,
        None,
    );
    let set_name = set_name.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (decision, verdict) = policy::evaluate_and_record(
                tx,
                &inv.context,
                &set_name,
                &input,
                Some(inv.command_id),
            )
            .await
            .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "decision_id": decision.decision_id.to_string(),
                "policy_revision": decision.policy_revision,
                "outcome": verdict.outcome.as_str(),
                "approval_requirements": verdict.approval_requirements,
                "unknowns": verdict.unknowns,
                "matched_rules": verdict.matched_rules,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("policy_decisions", decision.decision_id)],
                vec![effect(
                    EFFECT_POLICY_DECISION,
                    format!("policy-decision:{}", decision.decision_id),
                    input.book_id,
                    Some(decision.decision_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// Evaluate an AI-originated write against the workspace's default policy set
/// and record the decision (ADR-0011). Unlike the explicit
/// `workflow.policy.evaluate` command (which needs `policy:manage` because it
/// answers "what would policy say about this?" for arbitrary input), this is
/// the gate judging the caller's own write, so it needs no capability: the
/// decision row is itself the durable audit artifact and dedupes on the input
/// hash. A workspace that has never had a set gets the "review everything"
/// default first, so the gate works in a brand-new workspace and a missing set
/// is never read as permission.
pub async fn evaluate_agent_write(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    input: PolicyInput,
) -> Result<(PolicyDecisionRow, PolicyVerdict), WorkflowError> {
    let owned = ctx.clone();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            policy::evaluate_and_record_defaulting(
                tx,
                &owned,
                policy::DEFAULT_SET_NAME,
                &input,
                None,
            )
            .await
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Approval commands
// ---------------------------------------------------------------------------

/// `workflow.approval.request` — create the bound approval (+ WorkItem +
/// evidence artifact) inside one UoW.
pub async fn request_approval(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: NewApproval,
) -> Result<Execution, CommandError> {
    refuse_asked_elsewhere(&input.operation)?;
    let echo = serde_json::json!({
        "operation": input.operation,
        "contract_version": input.contract_version,
        "bound_digest": input.bound_digest,
        "source_kind": input.source_kind,
        "source_id": input.source_id,
        "source_version": input.source_version,
        "amount": input.amount,
        "currency": input.currency,
        "request_nonce": input.request_nonce,
        "book_id": opt_uuid_v(input.book_id),
    });
    let target = input.source_kind.clone().map(|kind| CommandTarget {
        resource_kind: kind,
        resource_id: input.source_id.clone().unwrap_or_default(),
        expected_version: input.source_version,
    });
    let env = envelope(
        ctx,
        OP_APPROVAL_REQUEST,
        idempotency_key,
        echo,
        target,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = approval::request(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "approval_id": out.approval.approval_id.to_string(),
                "state": out.approval.state.as_str(),
                "bound_digest": out.approval.bound_digest,
                "deduplicated": out.deduplicated,
                "work_item_id": opt_uuid_v(out.work_item_id),
                "evidence_id": opt_uuid_v(out.evidence_id),
                "expires_at": out.approval.expires_at.map(|e| e.to_rfc3339()),
            });
            let mut effects = vec![effect(
                EFFECT_APPROVAL,
                format!("approval:{}", out.approval.approval_id),
                out.approval.book_id,
                Some(out.approval.approval_id.to_string()),
            )];
            if let Some(wid) = out.work_item_id {
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    format!("work-item:{wid}"),
                    out.approval.book_id,
                    Some(wid.to_string()),
                ));
            }
            Ok(uow::succeeded(
                result,
                vec![bid("approvals", out.approval.approval_id)],
                effects,
            ))
        })
    })
    .await
}

/// Operations whose own command asks for their approval and sets who may decide
/// it. Nobody else may ask for one.
const ASKED_BY_THEIR_OWN_COMMAND: &[&str] = &[
    "close.period.reopen",
    "expenses.claim.post",
    "intercompany.counterpart.accept",
    "payables.bill.post",
    "payments.release",
    "procurement.po.decide",
    "procurement.requisition.decide",
    "projects.recurring.issue",
    "projects.wip.recognize",
];

/// `workflow.approval.request` as a caller outside the server reaches it: the
/// approver rules are held to [`approval::caller_spec`].
pub async fn request_approval_from_caller(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    mut input: NewApproval,
) -> Result<Execution, CommandError> {
    if ASKED_BY_THEIR_OWN_COMMAND.contains(&input.operation.trim()) {
        return Err(CommandError::forbidden("approval_asked_for_elsewhere"));
    }
    input.approver_spec = approval::caller_spec(input.approver_spec);
    request_approval(registry, ctx, idempotency_key, input).await
}

/// Operations whose own command decides their approval, together with the record
/// it is about: payroll keeps who may see it, and why it was sent back, to itself
/// (spec payroll-india, requirement 5.2).
pub(crate) const DECIDED_ELSEWHERE: &[&str] = &["payroll.run.post"];

/// Nor may anybody but that command ask for one: whoever asks sets who may
/// decide.
fn refuse_asked_elsewhere(operation: &str) -> Result<(), CommandError> {
    if DECIDED_ELSEWHERE.contains(&operation.trim()) {
        return Err(CommandError::forbidden("approval_asked_for_elsewhere"));
    }
    Ok(())
}

async fn refuse_decided_elsewhere(
    tx: &DatabaseTransaction,
    approval_id: &Uuid,
) -> Result<(), CommandError> {
    let elsewhere = approval::get(tx, approval_id)
        .await?
        .is_some_and(|a| DECIDED_ELSEWHERE.contains(&a.operation.as_str()));
    if elsewhere {
        return Err(CommandError::forbidden("approval_decided_elsewhere"));
    }
    Ok(())
}

/// `workflow.approval.decide` — append an APPROVE/REJECT step under the
/// row lock; terminal transitions resolve the approver WorkItem in the
/// same UoW. A decide-on-expired request marks EXPIRED and records a
/// DENIED outcome — both durable.
pub async fn decide_approval(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    approval_id: Uuid,
    decision: ApprovalStepDecision,
    reason: Option<String>,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "approval_id": approval_id.to_string(),
        "decision": decision.as_str(),
    });
    let env = envelope(
        ctx,
        OP_APPROVAL_DECIDE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "approvals".to_string(),
            resource_id: approval_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            refuse_decided_elsewhere(tx, &approval_id).await?;
            let outcome = approval::decide(
                tx,
                &inv.context,
                &inv,
                &approval_id,
                decision,
                reason.as_deref(),
            )
            .await
            .map_err(CommandError::from)?;
            match outcome {
                approval::DecideOutcome::Applied(row) => {
                    let result = serde_json::json!({
                        "approval_id": row.approval_id.to_string(),
                        "state": row.state.as_str(),
                        "decision": decision.as_str(),
                    });
                    Ok(uow::succeeded(
                        result,
                        vec![bid("approvals", row.approval_id)],
                        vec![effect(
                            EFFECT_APPROVAL_STEP,
                            format!("approval-step:{}:{}", row.approval_id, inv.command_id),
                            row.book_id,
                            Some(row.approval_id.to_string()),
                        )],
                    ))
                }
                approval::DecideOutcome::Expired(row) => {
                    let result = serde_json::json!({
                        "approval_id": row.approval_id.to_string(),
                        "state": row.state.as_str(),
                    });
                    Ok(uow::recorded(
                        OutcomeKind::Denied,
                        vocab::APPROVAL_STALE,
                        "approval_expired",
                        result,
                    ))
                }
            }
        })
    })
    .await
}

/// `workflow.approval.decide` as a person's command over the API (AI-first
/// surface, requirement 2.9). It is [`decide_approval`] behind one guard: an
/// APPROVE of a held AI approval is refused `FORBIDDEN ai_write_has_no_executor`
/// before anything is read for the decision or written, because approving it
/// would record a decision that nothing then runs (the executor that releases a
/// held AI write does not exist yet). REJECT is unaffected. The gate's own
/// decide calls go through [`decide_approval`] and never through this entry, so
/// a chat click that the gate decides is unchanged.
pub async fn decide_approval_command(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    approval_id: Uuid,
    decision: ApprovalStepDecision,
    reason: Option<String>,
) -> Result<Execution, CommandError> {
    if decision == ApprovalStepDecision::Approve {
        let held_ai = get_approval(registry, ctx, approval_id)
            .await?
            .is_some_and(|row| row.entity_id == ctx.entity_id() && approval::is_held_ai(&row));
        if held_ai {
            return Err(CommandError::forbidden(AI_WRITE_HAS_NO_EXECUTOR));
        }
    }
    decide_approval(
        registry,
        ctx,
        idempotency_key,
        approval_id,
        decision,
        reason,
    )
    .await
}

/// Approve a request as the policy engine (ADR-0011 ALLOW). Runs under
/// `workflow.approval.decide` so the receipt, audit and effects match a person's
/// decision; the actor of record is the policy decision.
pub async fn decide_approval_by_policy(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    approval_id: Uuid,
    decision_id: Uuid,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "approval_id": approval_id.to_string(),
        "decision": "APPROVE",
        "policy_decision_id": decision_id.to_string(),
    });
    let env = envelope(
        ctx,
        OP_APPROVAL_DECIDE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "approvals".to_string(),
            resource_id: approval_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            refuse_decided_elsewhere(tx, &approval_id).await?;
            let decision = policy::get_decision(tx, &decision_id)
                .await
                .map_err(CommandError::from)?
                .ok_or_else(|| {
                    CommandError::from(WorkflowError::not_found("policy_decisions", decision_id))
                })?;
            let row = approval::decide_by_policy(tx, &inv.context, &inv, &approval_id, &decision)
                .await
                .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "approval_id": row.approval_id.to_string(),
                "state": row.state.as_str(),
                "decision": "APPROVE",
                "decided_by": "POLICY",
            });
            Ok(uow::succeeded(
                result,
                vec![bid("approvals", row.approval_id)],
                vec![effect(
                    EFFECT_APPROVAL_STEP,
                    format!("approval-step:{}:{}", row.approval_id, inv.command_id),
                    row.book_id,
                    Some(row.approval_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `workflow.approval.revoke` — withdraw a live approval.
pub async fn revoke_approval(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    approval_id: Uuid,
    reason: Option<String>,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "approval_id": approval_id.to_string(),
        "reason": reason,
    });
    let env = envelope(
        ctx,
        OP_APPROVAL_REVOKE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "approvals".to_string(),
            resource_id: approval_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let row = approval::revoke(tx, &inv.context, &inv, &approval_id, reason.as_deref())
                .await
                .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "approval_id": row.approval_id.to_string(),
                "state": row.state.as_str(),
            });
            Ok(uow::succeeded(
                result,
                vec![bid("approvals", row.approval_id)],
                vec![],
            ))
        })
    })
    .await
}

/// `workflow.approvals.expire_overdue` — the lazy-transition sweep.
pub async fn expire_overdue_approvals(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
) -> Result<Execution, CommandError> {
    let env = envelope(
        ctx,
        OP_APPROVALS_EXPIRE,
        idempotency_key,
        serde_json::json!({}),
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, _inv| {
        Box::pin(async move {
            let count = approval::expire_overdue(tx)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({ "expired": count }),
                vec![],
                vec![],
            ))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// WorkItem commands
// ---------------------------------------------------------------------------

/// `workflow.workitem.create` — the typed-creation path; domain lanes also
/// call `workitem::create` directly inside their own UoW.
pub async fn create_work_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: NewWorkItem,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "item_type": input.item_type,
        "queue": input.queue,
        "title_key": input.title_key,
        "dedupe_key": input.dedupe_key,
        "required": input.required,
    });
    let env = envelope(
        ctx,
        OP_WORKITEM_CREATE,
        idempotency_key,
        echo,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (item, deduped) = workitem::create(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "work_item_id": item.work_item_id.to_string(),
                "status": item.status.as_str(),
                "deduplicated": deduped,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("work_items", item.work_item_id)],
                vec![effect(
                    EFFECT_WORK_ITEM,
                    format!("work-item:{}", item.work_item_id),
                    item.book_id,
                    Some(item.work_item_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `workflow.workitem.claim` — single-owner lease; competing claims get
/// `lease_lost`, never a second owner.
pub async fn claim_work_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    work_item_id: Uuid,
    worker: &str,
    lease_ms: i64,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "work_item_id": work_item_id.to_string(),
        "worker": worker,
        "lease_ms": lease_ms,
    });
    let env = envelope(
        ctx,
        OP_WORKITEM_CLAIM,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "work_items".to_string(),
            resource_id: work_item_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    let worker = worker.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = workitem::claim(tx, &inv.context, &work_item_id, &worker, lease_ms)
                .await
                .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "work_item_id": out.item.work_item_id.to_string(),
                "status": out.item.status.as_str(),
                "lease_owner": out.lease.owner,
                "fencing": out.lease.fencing,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("work_items", out.item.work_item_id)],
                vec![],
            ))
        })
    })
    .await
}

/// `workflow.workitem.claim_next` — SKIP-LOCKED queue drain.
pub async fn claim_next_work_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    queue: &str,
    worker: &str,
    lease_ms: i64,
    limit: i64,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "queue": queue,
        "worker": worker,
        "lease_ms": lease_ms,
        "limit": limit,
    });
    let env = envelope(
        ctx,
        OP_WORKITEM_CLAIM_NEXT,
        idempotency_key,
        echo,
        None,
        None,
        None,
    );
    let queue = queue.to_string();
    let worker = worker.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let outs = workitem::claim_next(tx, &inv.context, &queue, &worker, lease_ms, limit)
                .await
                .map_err(CommandError::from)?;
            let items: Vec<serde_json::Value> = outs
                .iter()
                .map(|o| {
                    serde_json::json!({
                        "work_item_id": o.item.work_item_id.to_string(),
                        "queue": o.item.queue,
                        "fencing": o.lease.fencing,
                    })
                })
                .collect();
            let ids: Vec<BusinessId> = outs
                .iter()
                .map(|o| bid("work_items", o.item.work_item_id))
                .collect();
            Ok(uow::succeeded(
                serde_json::json!({ "claimed": items }),
                ids,
                vec![],
            ))
        })
    })
    .await
}

/// `workflow.workitem.transition` — the fenced lifecycle move.
pub async fn transition_work_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    work_item_id: Uuid,
    spec: TransitionSpec,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "work_item_id": work_item_id.to_string(),
        "to": spec.to.as_str(),
        "worker": spec.worker,
        "fencing": spec.fencing,
    });
    let env = envelope(
        ctx,
        OP_WORKITEM_TRANSITION,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "work_items".to_string(),
            resource_id: work_item_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let item = workitem::transition(tx, &inv.context, &inv, &work_item_id, &spec)
                .await
                .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "work_item_id": item.work_item_id.to_string(),
                "status": item.status.as_str(),
            });
            Ok(uow::succeeded(
                result,
                vec![bid("work_items", item.work_item_id)],
                vec![],
            ))
        })
    })
    .await
}

/// `workflow.workitems.sync_dead_letters` — drain the workitems channel.
pub async fn sync_dead_letter_work_items(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    limit: i64,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({ "limit": limit });
    let env = envelope(
        ctx,
        OP_WORKITEMS_SYNC_DEAD,
        idempotency_key,
        echo,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let items = workitem::sync_dead_letter_events(tx, &inv.context, limit)
                .await
                .map_err(CommandError::from)?;
            let ids: Vec<serde_json::Value> = items
                .iter()
                .map(|i| {
                    serde_json::json!({
                        "work_item_id": i.work_item_id.to_string(),
                        "reason_code": i.reason_code,
                    })
                })
                .collect();
            let bids: Vec<BusinessId> = items
                .iter()
                .map(|i| bid("work_items", i.work_item_id))
                .collect();
            let effects: Vec<NewEffect> = items
                .iter()
                .map(|i| {
                    effect(
                        EFFECT_WORK_ITEM,
                        format!("work-item:{}", i.work_item_id),
                        i.book_id,
                        Some(i.work_item_id.to_string()),
                    )
                })
                .collect();
            Ok(uow::succeeded(
                serde_json::json!({ "projected": ids }),
                bids,
                effects,
            ))
        })
    })
    .await
}

/// `workflow.dead_letter.resolve` — mark the P08 dead letter resolved and
/// resolve its projected WorkItems from the committed result, in one UoW.
pub async fn resolve_dead_letter(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    dead_letter_id: Uuid,
    resolution: &str,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "dead_letter_id": dead_letter_id.to_string(),
        "resolution": resolution,
    });
    let env = envelope(
        ctx,
        OP_DEAD_LETTER_RESOLVE,
        idempotency_key,
        echo,
        Some(CommandTarget {
            resource_kind: "dead_letters".to_string(),
            resource_id: dead_letter_id.to_string(),
            expected_version: None,
        }),
        None,
        None,
    );
    let resolution = resolution.to_string();
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            jobs::dead::resolve(tx, dead_letter_id, &resolution)
                .await
                .map_err(WorkflowError::from)?;
            let resolved_items = workitem::resolve_source_items(
                tx,
                "dead_letters",
                &dead_letter_id.to_string(),
                &resolution,
                inv.command_id,
            )
            .await
            .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "dead_letter_id": dead_letter_id.to_string(),
                "work_items_resolved": resolved_items,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("dead_letters", dead_letter_id)],
                vec![],
            ))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Preview commands
// ---------------------------------------------------------------------------

/// `workflow.preview.create` — materialize the plan (the artifact IS the
/// committed output; the domain write it plans is NOT run).
pub async fn create_preview(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: NewPreview,
) -> Result<Execution, CommandError> {
    let echo = serde_json::json!({
        "command_type": input.command_type,
        "contract_version": input.contract_version,
        "bound_digest": input.bound_digest,
        "target": input.target,
        "policy_set_name": input.policy_set_name,
    });
    let env = envelope(
        ctx,
        OP_PREVIEW_CREATE,
        idempotency_key,
        echo,
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (row, deduped) = preview::materialize(tx, &inv.context, &input)
                .await
                .map_err(CommandError::from)?;
            let result = serde_json::json!({
                "preview_id": row.preview_id.to_string(),
                "status": row.status.as_str(),
                "bound_digest": row.bound_digest,
                "deduplicated": deduped,
                "policy_decision_id": opt_uuid_v(row.policy_decision_id),
                "policy_revision": opt_s(row.policy_revision.clone()),
                "policy_outcome": row.policy_outcome.map(|o| o.as_str()),
                "plan": row.plan,
                "expires_at": row.expires_at.map(|e| e.to_rfc3339()),
                "evidence_id": opt_uuid_v(row.evidence_id),
            });
            Ok(uow::succeeded(
                result,
                vec![bid("action_previews", row.preview_id)],
                vec![effect(
                    EFFECT_ACTION_PREVIEW,
                    format!("action-preview:{}", row.preview_id),
                    row.book_id,
                    Some(row.preview_id.to_string()),
                )],
            ))
        })
    })
    .await
}

/// `workflow.previews.expire_overdue` — the lazy-transition sweep.
pub async fn expire_overdue_previews(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
) -> Result<Execution, CommandError> {
    let env = envelope(
        ctx,
        OP_PREVIEWS_EXPIRE,
        idempotency_key,
        serde_json::json!({}),
        None,
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, _inv| {
        Box::pin(async move {
            let count = preview::expire_overdue(tx)
                .await
                .map_err(CommandError::from)?;
            Ok(uow::succeeded(
                serde_json::json!({ "expired": count }),
                vec![],
                vec![],
            ))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// The bound executor — reference implementation of §17.3 execute
// ---------------------------------------------------------------------------

/// `workflow.execute` — consume a preview (and optionally a bound
/// approval) and record the intended effects. This is the reference
/// bound-execution path P11+ lanes mirror: verify the preview's freshness
/// window, verify the approval binds this exact intent, then materialize
/// the plan's effects — all inside this command's UoW.
///
/// Stale-bound denials (`APPROVAL_STALE`, `APPROVAL_REQUIRED`) are
/// recorded terminal outcomes — the stale/EXPIRED mark and the denied
/// receipt commit together.
pub async fn execute_bound(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    input: ExecuteInput,
) -> Result<Execution, CommandError> {
    let bound_digest = intent_digest(ctx, &input.intent).map_err(CommandError::from)?;
    let echo = serde_json::json!({
        "intent": input.intent,
        "preview_id": opt_uuid_v(input.preview_id),
        "approval_id": opt_uuid_v(input.approval_id),
        "observed": {
            "source_version": input.observed.source_version,
            "beneficiary_revision": input.observed.beneficiary_revision,
        },
    });
    let env = envelope(
        ctx,
        OP_EXECUTE,
        idempotency_key,
        echo,
        None,
        input.approval_id,
        None,
    );
    let preview_id = input.preview_id;
    let approval_id = input.approval_id;
    let observed = input.observed;
    let intent = input.intent;
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let denied = |code: &'static str, reason: &'static str, detail: serde_json::Value| {
                uow::recorded(OutcomeKind::Denied, code, reason, detail)
            };

            // 1. Preview freshness — marks STALE/EXPIRED in-tx when a bound
            //    fact moved; stale errors record the denial.
            let preview_row = if let Some(pid) = preview_id {
                match preview::verify_fresh(tx, &inv.context, &inv, &pid, &bound_digest, &observed)
                    .await
                {
                    Ok(row) => Some(row),
                    Err(e) if e.code() == vocab::APPROVAL_STALE => {
                        return Ok(denied(
                            vocab::APPROVAL_STALE,
                            "preview_stale",
                            serde_json::json!({
                                "preview_id": pid.to_string(),
                                "reason": e.reason(),
                            }),
                        ));
                    }
                    Err(e) => return Err(map_bind_err(e)),
                }
            } else {
                None
            };

            // 2. Approval binding (non-consuming) — digest/scope/state/
            //    resource-fact checks inside the UoW. A wrong binding is
            //    FORBIDDEN (rollback, no committed outcome); a moved world
            //    records the denial so the in-tx EXPIRED mark persists.
            let bound_approval = if let Some(aid) = approval_id {
                match approval::verify_binding(
                    tx,
                    &inv.context,
                    &inv,
                    &aid,
                    &bound_digest,
                    &observed,
                )
                .await
                {
                    Ok(row) => Some(row),
                    Err(e)
                        if e.code() == vocab::APPROVAL_STALE
                            || e.code() == vocab::APPROVAL_REQUIRED =>
                    {
                        return Ok(denied(
                            e.code(),
                            "approval_bind_failed",
                            serde_json::json!({
                                "approval_id": aid.to_string(),
                                "reason": e.reason(),
                            }),
                        ));
                    }
                    Err(e) => return Err(map_bind_err(e)),
                }
            } else {
                None
            };

            // 3. Policy gate — the recorded decision from the preview (or
            //    a fresh evaluation for preview-less executions) governs
            //    what may execute. DENY never executes; REQUIRE_APPROVAL
            //    needs the bound approval. Runs after binding checks so a
            //    mismatched digest/scope surfaces its own reason.
            let (policy_outcome, policy_decision_id) = if let Some(row) = &preview_row {
                (row.policy_outcome, row.policy_decision_id)
            } else {
                let intent_cmd = intent
                    .get("command_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                let policy_input = PolicyInput {
                    command_type: intent_cmd.to_string(),
                    contract_version: intent
                        .get("contract_version")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(1) as i32,
                    book_id: inv.context.book_id(),
                    target: intent.get("target").cloned(),
                    payload_digest: bound_digest.clone(),
                    facts: intent
                        .get("payload")
                        .and_then(|p| p.get("facts"))
                        .cloned()
                        .unwrap_or(serde_json::json!({})),
                };
                let (decision, verdict) = policy::evaluate_and_record(
                    tx,
                    &inv.context,
                    "default",
                    &policy_input,
                    Some(inv.command_id),
                )
                .await
                .map_err(CommandError::from)?;
                (Some(verdict.outcome), Some(decision.decision_id))
            };
            match policy_outcome {
                Some(PolicyEffect::Deny) => {
                    return Ok(denied(
                        vocab::FORBIDDEN,
                        "policy_denied",
                        serde_json::json!({
                            "policy_decision_id": policy_decision_id.map(|d| d.to_string()),
                        }),
                    ));
                }
                Some(PolicyEffect::RequireApproval) if approval_id.is_none() => {
                    return Ok(denied(
                        vocab::APPROVAL_REQUIRED,
                        "approval_required",
                        serde_json::json!({
                            "policy_decision_id": policy_decision_id.map(|d| d.to_string()),
                        }),
                    ));
                }
                _ => {}
            }

            // 4. Consume the checked binding — only now, after every gate
            //    passed, so a denied command never consumes authority.
            if let Some(bound) = &bound_approval {
                approval::consume_binding(tx, &inv.context, &inv, bound)
                    .await
                    .map_err(CommandError::from)?;
            }

            // 5. The plan's effects materialize — for a preview-bound
            //    execution the recorded plan IS what runs (§17.3).
            let mut effects: Vec<NewEffect> = Vec::new();
            let mut business_ids: Vec<BusinessId> = vec![];
            if let Some(row) = &preview_row {
                business_ids.push(bid("action_previews", row.preview_id));
                if let Some(arr) = row.intended_effects.as_array() {
                    for (i, e) in arr.iter().enumerate() {
                        let kind = e
                            .get("effect_kind")
                            .or_else(|| e.get("kind"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("EXECUTED_EFFECT");
                        let key = e
                            .get("key")
                            .or_else(|| e.get("effect_key"))
                            .and_then(|v| v.as_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("preview-effect:{i}"));
                        let book = e
                            .get("target_book_id")
                            .or_else(|| e.get("book_id"))
                            .and_then(|v| v.as_str())
                            .and_then(|s| Uuid::parse_str(s).ok());
                        let result_ref = e
                            .get("result_ref")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        effects.push(effect(kind, key, book, result_ref));
                    }
                }
            }
            if let Some(aid) = approval_id {
                business_ids.push(bid("approvals", aid));
            }

            let result = serde_json::json!({
                "executed": true,
                "command_id": inv.command_id.to_string(),
                "preview_id": opt_uuid_v(preview_id),
                "approval_id": opt_uuid_v(approval_id),
                "bound_digest": bound_digest,
                "policy_outcome": policy_outcome.map(|o| o.as_str()),
                "policy_decision_id": opt_uuid_v(policy_decision_id),
                "effects": effects.len(),
            });
            Ok(uow::succeeded(result, business_ids, effects))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// Reads — the same entity/book fence as commands
// ---------------------------------------------------------------------------

pub async fn get_approval(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    approval_id: Uuid,
) -> Result<Option<ApprovalRow>, WorkflowError> {
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { approval::get(tx, &approval_id).await })
    })
    .await
}

pub async fn list_approvals(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    state: Option<ApprovalState>,
    limit: i64,
) -> Result<Vec<ApprovalRow>, WorkflowError> {
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { approval::list(tx, entity, state, limit).await })
    })
    .await
}

/// Everything needed to put the rule in words for approvals judged by these
/// decisions: the decisions, and the rules of each set they were judged by.
pub struct DecisionWords {
    pub decisions: std::collections::BTreeMap<Uuid, PolicyDecisionRow>,
    pub rules: std::collections::BTreeMap<Uuid, Vec<PolicyRuleRow>>,
}

/// Read the recorded decisions and their sets' rules in one transaction (two
/// statements, whatever the number of approvals).
pub async fn decision_words(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    decision_ids: Vec<Uuid>,
) -> Result<DecisionWords, WorkflowError> {
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move {
            let decisions = policy::decisions_by_ids(tx, entity, &decision_ids).await?;
            let mut set_ids: Vec<Uuid> = decisions.iter().filter_map(|d| d.policy_set_id).collect();
            set_ids.sort();
            set_ids.dedup();
            let mut rules: std::collections::BTreeMap<Uuid, Vec<PolicyRuleRow>> =
                std::collections::BTreeMap::new();
            for rule in policy::rules_for_sets(tx, &set_ids).await? {
                rules.entry(rule.policy_set_id).or_default().push(rule);
            }
            Ok(DecisionWords {
                decisions: decisions.into_iter().map(|d| (d.decision_id, d)).collect(),
                rules,
            })
        })
    })
    .await
}

pub async fn list_approval_steps(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    approval_id: Uuid,
) -> Result<Vec<ApprovalStepRow>, WorkflowError> {
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { approval::steps_for(tx, &approval_id).await })
    })
    .await
}

pub async fn get_work_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    work_item_id: Uuid,
) -> Result<Option<WorkItemRow>, WorkflowError> {
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { workitem::get(tx, &work_item_id).await })
    })
    .await
}

pub async fn list_work_items(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    queue: Option<String>,
    status: Option<WorkItemStatus>,
    limit: i64,
) -> Result<Vec<WorkItemRow>, WorkflowError> {
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { workitem::list(tx, entity, queue.as_deref(), status, limit).await })
    })
    .await
}

pub async fn get_preview(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    preview_id: Uuid,
) -> Result<Option<ActionPreviewRow>, WorkflowError> {
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { preview::get(tx, &preview_id).await })
    })
    .await
}

pub async fn list_previews(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    status: Option<PreviewStatus>,
    limit: i64,
) -> Result<Vec<ActionPreviewRow>, WorkflowError> {
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { preview::list(tx, entity, status, limit).await })
    })
    .await
}

pub async fn get_policy_set(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    name: &str,
    revision: i32,
) -> Result<Option<PolicySetRow>, WorkflowError> {
    let entity = ctx.entity_id();
    let name = name.to_string();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { policy::get_set(tx, entity, &name, revision).await })
    })
    .await
}

pub async fn list_policy_decisions(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    limit: i64,
) -> Result<Vec<PolicyDecisionRow>, WorkflowError> {
    let entity = ctx.entity_id();
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { policy::list_decisions(tx, entity, limit).await })
    })
    .await
}

pub async fn list_policy_rules(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    policy_set_id: Uuid,
) -> Result<Vec<PolicyRuleRow>, WorkflowError> {
    with_tenant_tx(registry, ctx, move |tx| {
        Box::pin(async move { policy::rules_for(tx, &policy_set_id).await })
    })
    .await
}
