//! The lane's command surface — typed commands dispatched through
//! `uow::execute` (receipt + effects + audit in one tx). Nothing in
//! this lane declares a `posting` scope: commitments are a ledger-side
//! reservation, drafts are unposted documents, WIP rows are labeled
//! computations — money facts reach the ledger only through the
//! documents lane's issue path.
//!
//! Capability map (fixed §8.1 vocabulary — see contract-impact.md):
//! - project/cost-center/budget/milestone/rate/template/driver/wip-policy
//!   admin → `policy:manage`
//! - commitment create/submit/cancel + entry create + usage → `bill:draft`
//! - commitment commit/consume/release + entry approve → `bill:approve`
//! - entry price + wip evaluate/recognize + allocation run → `journal:adjust`
//! - entry mark_billed (downstream billing hook) → `invoice:issue`
//! - recurring draft generation → `invoice:draft` (INVOICE) or
//!   `bill:draft` (BILL) — side-keyed by the template's document_kind
//! - `projects.pnl` aggregate → `report:export`; per-worker detail →
//!   `audit:read`

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{roles::capability, RequestChannel, ResolvedExecutionContext};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::allocations;
use super::budgets;
use super::commitments;
use super::entries;
use super::error::ProjectsError;
use super::jobs::RecurringGenerateHandler;
use super::pnl;
use super::project;
use super::rates;
use super::recurring;
use super::types::*;
use super::wip;

// ---------------------------------------------------------------------------
// Command-type vocabulary
// ---------------------------------------------------------------------------

pub const OP_COST_CENTER_CREATE: &str = "projects.cost_center.create";
pub const OP_PROJECT_CREATE: &str = "projects.project.create";
pub const OP_PROJECT_TRANSITION: &str = "projects.project.transition";
pub const OP_MILESTONE_CREATE: &str = "projects.milestone.create";
pub const OP_MILESTONE_TRANSITION: &str = "projects.milestone.transition";
pub const OP_BUDGET_CREATE: &str = "projects.budget.create";
pub const OP_BUDGET_CLOSE: &str = "projects.budget.close";
pub const OP_COMMITMENT_CREATE: &str = "projects.commitment.create";
pub const OP_COMMITMENT_SUBMIT: &str = "projects.commitment.submit";
pub const OP_COMMITMENT_COMMIT: &str = "projects.commitment.commit";
pub const OP_COMMITMENT_CONSUME: &str = "projects.commitment.consume";
pub const OP_COMMITMENT_RELEASE: &str = "projects.commitment.release";
pub const OP_COMMITMENT_CANCEL: &str = "projects.commitment.cancel";
pub const OP_TIME_CREATE: &str = "projects.time.create";
pub const OP_TIME_PRICE: &str = "projects.time.price";
pub const OP_TIME_TRANSITION: &str = "projects.time.transition";
pub const OP_ENTRY_MARK_BILLED: &str = "projects.entry.mark_billed";
pub const OP_COST_CREATE: &str = "projects.cost.create";
pub const OP_COST_TRANSITION: &str = "projects.cost.transition";
pub const OP_RATE_PROFILE_CREATE: &str = "projects.rate_profile.create";
pub const OP_RATE_PROFILE_RETIRE: &str = "projects.rate_profile.retire";
pub const OP_RATE_VERSION_CREATE: &str = "projects.rate_version.create";
pub const OP_RATE_VERSION_TRANSITION: &str = "projects.rate_version.transition";
pub const OP_TEMPLATE_CREATE: &str = "projects.recurring.create";
pub const OP_TEMPLATE_TRANSITION: &str = "projects.recurring.transition";
pub const OP_TEMPLATE_VERSION: &str = "projects.recurring.add_version";
pub const OP_TEMPLATE_CANCEL: &str = "projects.recurring.cancel";
pub const OP_TEMPLATE_RENEW: &str = "projects.recurring.renew";
pub const OP_RECURRING_SCAN: &str = "projects.recurring.scan";
pub const OP_OCCURRENCE_GENERATE: &str = "projects.recurring.generate";
pub const OP_OCCURRENCE_REPAIR: &str = "projects.recurring.repair";
pub const OP_USAGE_RECORD: &str = "projects.recurring.usage";
pub const OP_WIP_POLICY_CREATE: &str = "projects.wip_policy.create";
pub const OP_WIP_POLICY_RETIRE: &str = "projects.wip_policy.retire";
pub const OP_WIP_EVALUATE: &str = "projects.wip.evaluate";
pub const OP_WIP_RECOGNIZE_REQUEST: &str = "projects.wip.recognize.request";
pub const OP_WIP_RECOGNIZE: &str = "projects.wip.recognize";
pub const OP_DRIVER_CREATE: &str = "projects.driver.create";
pub const OP_DRIVER_RETIRE: &str = "projects.driver.retire";
pub const OP_ALLOCATION_RUN: &str = "projects.allocation.run";
pub const OP_PNL: &str = "projects.pnl";
pub const OP_PNL_WORKER: &str = "projects.pnl.worker";

const EFFECT_PROJECT: &str = "PROJ_PROJECT";
const EFFECT_BUDGET: &str = "PROJ_BUDGET";
const EFFECT_COMMITMENT: &str = "PROJ_COMMITMENT";
const EFFECT_TIME: &str = "PROJ_TIME_ENTRY";
const EFFECT_COST: &str = "PROJ_COST_ENTRY";
const EFFECT_RATE: &str = "PROJ_RATE";
const EFFECT_TEMPLATE: &str = "PROJ_RECUR_TEMPLATE";
const EFFECT_OCCURRENCE: &str = "PROJ_RECUR_OCCURRENCE";
const EFFECT_WIP: &str = "PROJ_WIP";
const EFFECT_ALLOCATION: &str = "PROJ_ALLOCATION";
const EFFECT_JOB: &str = "JOB";
const EFFECT_APPROVAL: &str = "APPROVAL";
#[allow(dead_code)]
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";
const EFFECT_DRAFT: &str = "COMMERCIAL_DRAFT";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), ProjectsError> {
    if !ctx.has_capability(cap) {
        return Err(ProjectsError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

/// One of several capabilities suffices (side-keyed commands).
fn require_any(ctx: &ResolvedExecutionContext, caps: &[&str]) -> Result<(), ProjectsError> {
    if caps.iter().any(|c| ctx.has_capability(c)) {
        return Ok(());
    }
    Err(ProjectsError::forbidden(format!(
        "capability:{}",
        caps.join("|")
    )))
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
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
        // Nothing in this lane posts to the ledger.
        posting: None,
    }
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

fn money(d: &Decimal) -> serde_json::Value {
    crate::render::format_money(d).into()
}

fn opt_u(v: Option<Uuid>) -> serde_json::Value {
    v.map(|u| u.to_string().into())
        .unwrap_or(serde_json::Value::Null)
}

fn opt_s(v: &Option<String>) -> serde_json::Value {
    v.clone()
        .map(serde_json::Value::String)
        .unwrap_or(serde_json::Value::Null)
}

fn opt_d(v: &Option<crate::finance::context::AccountingDate>) -> serde_json::Value {
    v.map(|d| d.to_db_string())
        .map(serde_json::Value::String)
        .unwrap_or(serde_json::Value::Null)
}

// ---------------------------------------------------------------------------
// JSON views
// ---------------------------------------------------------------------------

fn project_json(p: &Project) -> serde_json::Value {
    serde_json::json!({
        "project_id": p.project_id.to_string(),
        "entity_id": p.entity_id.to_string(),
        "code": p.code,
        "name": p.name,
        "book_id": opt_u(p.book_id),
        "customer_party_id": opt_u(p.customer_party_id),
        "cost_center_id": opt_u(p.cost_center_id),
        "default_rate_profile_id": opt_u(p.default_rate_profile_id),
        "dimension_set_id": opt_u(p.dimension_set_id),
        "currency": p.currency,
        "lifecycle": p.lifecycle.as_str(),
        "privacy": p.privacy.as_str(),
        "row_version": p.row_version,
    })
}

fn cost_center_json(c: &CostCenter) -> serde_json::Value {
    serde_json::json!({
        "cost_center_id": c.cost_center_id.to_string(),
        "entity_id": c.entity_id.to_string(),
        "code": c.code,
        "name": c.name,
        "manager_id": opt_u(c.manager_id),
        "lifecycle": c.lifecycle.as_str(),
        "row_version": c.row_version,
    })
}

fn budget_json(b: &ProjectBudget) -> serde_json::Value {
    serde_json::json!({
        "budget_id": b.budget_id.to_string(),
        "entity_id": b.entity_id.to_string(),
        "project_id": b.project_id.to_string(),
        "name": b.name,
        "currency": b.currency,
        "enforcement": b.enforcement.as_str(),
        "period_start": b.period_start.to_db_string(),
        "period_end": b.period_end.to_db_string(),
        "limit_amount": money(&b.limit_amount),
        "reserved": money(&b.reserved),
        "committed": money(&b.committed),
        "accrued": money(&b.accrued),
        "invoiced": money(&b.invoiced),
        "paid": money(&b.paid),
        "released": money(&b.released),
        "lifecycle": b.lifecycle.as_str(),
        "row_version": b.row_version,
    })
}

fn commitment_json(c: &Commitment) -> serde_json::Value {
    serde_json::json!({
        "commitment_id": c.commitment_id.to_string(),
        "entity_id": c.entity_id.to_string(),
        "project_id": c.project_id.to_string(),
        "budget_id": opt_u(c.budget_id),
        "party_id": opt_u(c.party_id),
        "currency": c.currency,
        "amount": money(&c.amount),
        "committed_amount": money(&c.committed_amount),
        "consumed_amount": money(&c.consumed_amount),
        "outstanding": money(&c.outstanding()),
        "lifecycle": c.lifecycle.as_str(),
        "row_version": c.row_version,
    })
}

fn time_entry_json(e: &TimeEntry) -> serde_json::Value {
    serde_json::json!({
        "time_entry_id": e.time_entry_id.to_string(),
        "project_id": e.project_id.to_string(),
        "worker_principal_id": e.worker_principal_id.to_string(),
        "rate_key": e.rate_key,
        "work_date": e.work_date.to_db_string(),
        "hours": e.hours.to_string(),
        "classification": e.classification.as_str(),
        "lifecycle": e.lifecycle.as_str(),
        "rate_version_no": e.rate_version_no,
        "unit_price": e.unit_price.as_ref().map(money).unwrap_or(serde_json::Value::Null),
        "priced_amount": e.priced_amount.as_ref().map(money).unwrap_or(serde_json::Value::Null),
        "billed_state": e.billed_state.as_str(),
        "row_version": e.row_version,
    })
}

fn cost_entry_json(e: &CostEntry) -> serde_json::Value {
    serde_json::json!({
        "cost_entry_id": e.cost_entry_id.to_string(),
        "project_id": e.project_id.to_string(),
        "entry_date": e.entry_date.to_db_string(),
        "currency": e.currency,
        "amount": money(&e.amount),
        "classification": e.classification.as_str(),
        "lifecycle": e.lifecycle.as_str(),
        "billed_state": e.billed_state.as_str(),
        "row_version": e.row_version,
    })
}

fn milestone_json(m: &Milestone) -> serde_json::Value {
    serde_json::json!({
        "milestone_id": m.milestone_id.to_string(),
        "project_id": m.project_id.to_string(),
        "seq": m.seq,
        "name": m.name,
        "due_date": opt_d(&m.due_date),
        "amount": m.amount.as_ref().map(money).unwrap_or(serde_json::Value::Null),
        "lifecycle": m.lifecycle.as_str(),
        "row_version": m.row_version,
    })
}

fn rate_profile_json(p: &RateProfile) -> serde_json::Value {
    serde_json::json!({
        "rate_profile_id": p.rate_profile_id.to_string(),
        "entity_id": p.entity_id.to_string(),
        "name": p.name,
        "currency": p.currency,
        "lifecycle": p.lifecycle.as_str(),
        "row_version": p.row_version,
    })
}

fn rate_version_json(v: &RateVersion) -> serde_json::Value {
    serde_json::json!({
        "rate_version_id": v.rate_version_id.to_string(),
        "rate_profile_id": v.rate_profile_id.to_string(),
        "version_no": v.version_no,
        "effective_from": v.effective_from.to_db_string(),
        "effective_to": opt_d(&v.effective_to),
        "lifecycle": v.lifecycle.as_str(),
        "row_version": v.row_version,
    })
}

fn template_version_json(v: &RecurTemplateVersion) -> serde_json::Value {
    serde_json::json!({
        "template_version_id": v.template_version_id.to_string(),
        "template_id": v.template_id.to_string(),
        "version_no": v.version_no,
        "effective_from": v.effective_from.to_db_string(),
        "spec": v.spec,
    })
}

fn template_json(t: &RecurTemplate) -> serde_json::Value {
    serde_json::json!({
        "template_id": t.template_id.to_string(),
        "entity_id": t.entity_id.to_string(),
        "code": t.code,
        "project_id": opt_u(t.project_id),
        "party_id": t.party_id.to_string(),
        "document_kind": t.document_kind.as_str(),
        "generation_mode": t.generation_mode.as_str(),
        "currency": t.currency,
        "frequency": t.frequency.as_str(),
        "start_date": t.start_date.to_db_string(),
        "end_date": opt_d(&t.end_date),
        "cycles_total": t.cycles_total,
        "renewal": t.renewal.as_str(),
        "lifecycle": t.lifecycle.as_str(),
        "next_period_start": t.next_period_start.to_db_string(),
        "generated_count": t.generated_count,
        "renewals_used": t.renewals_used,
        "row_version": t.row_version,
    })
}

fn occurrence_json(o: &RecurOccurrence) -> serde_json::Value {
    serde_json::json!({
        "occurrence_id": o.occurrence_id.to_string(),
        "template_id": o.template_id.to_string(),
        "occurrence_key": o.occurrence_key,
        "period_start": o.period_start.to_db_string(),
        "period_end": o.period_end.to_db_string(),
        "occurrence_index": o.occurrence_index,
        "state": o.state.as_str(),
        "template_version_no": o.template_version_no,
        "expected_amount": o.expected_amount.as_ref().map(money).unwrap_or(serde_json::Value::Null),
        "draft_header_id": opt_u(o.draft_header_id),
        "approval_id": opt_u(o.approval_id),
        "job_id": opt_u(o.job_id),
        "failure_reason": opt_s(&o.failure_reason),
        "row_version": o.row_version,
    })
}

fn wip_policy_json(p: &WipPolicy) -> serde_json::Value {
    serde_json::json!({
        "policy_id": p.policy_id.to_string(),
        "code": p.code,
        "name": p.name,
        "version_no": p.version_no,
        "method": p.method.as_str(),
        "lifecycle": p.lifecycle.as_str(),
        "row_version": p.row_version,
    })
}

fn wip_evaluation_json(e: &WipEvaluation) -> serde_json::Value {
    serde_json::json!({
        "evaluation_id": e.evaluation_id.to_string(),
        "project_id": e.project_id.to_string(),
        "policy_id": e.policy_id.to_string(),
        "policy_version_no": e.policy_version_no,
        "kind": e.kind.as_str(),
        "as_of": e.as_of.to_db_string(),
        "currency": e.currency,
        "cost_total": money(&e.cost_total),
        "billed_total": money(&e.billed_total),
        "wip_amount": money(&e.wip_amount),
        "recognizes_evaluation_id": opt_u(e.recognizes_evaluation_id),
        "approval_id": opt_u(e.approval_id),
    })
}

fn driver_json(d: &AllocationDriver) -> serde_json::Value {
    serde_json::json!({
        "driver_id": d.driver_id.to_string(),
        "code": d.code,
        "name": d.name,
        "kind": d.kind.as_str(),
        "lifecycle": d.lifecycle.as_str(),
        "row_version": d.row_version,
    })
}

fn allocation_json(a: &Allocation, lines: &[AllocationLine]) -> serde_json::Value {
    serde_json::json!({
        "allocation_id": a.allocation_id.to_string(),
        "driver_id": a.driver_id.to_string(),
        "driver_version": a.driver_version,
        "pool_amount": money(&a.pool_amount),
        "currency": a.currency,
        "source_ref": a.source_ref,
        "as_of": a.as_of.to_db_string(),
        "lines": lines.iter().map(|l| serde_json::json!({
            "allocation_line_id": l.allocation_line_id.to_string(),
            "seq": l.seq,
            "project_id": opt_u(l.project_id),
            "cost_center_id": opt_u(l.cost_center_id),
            "weight": l.weight.to_string(),
            "amount": money(&l.amount),
        })).collect::<Vec<_>>(),
    })
}

fn pnl_json(p: &pnl::ProjectPnl) -> serde_json::Value {
    serde_json::json!({
        "project_id": p.project_id.to_string(),
        "code": p.code,
        "currency": p.currency,
        "as_of": p.as_of.to_db_string(),
        "posted": {
            "revenue": money(&p.posted.revenue),
            "cost": money(&p.posted.cost),
            "margin": money(&p.posted.margin),
        },
        "committed": {
            "open_commitments": money(&p.committed.open_commitments),
            "open_count": p.committed.open_count,
        },
        "forecast": {
            "unbilled_priced": money(&p.forecast.unbilled_priced),
            "wip_amount": p.forecast.wip_amount.as_ref().map(money).unwrap_or(serde_json::Value::Null),
            "recurring_expected": money(&p.forecast.recurring_expected),
        },
        "budgets": p.budgets.iter().map(budget_json).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------
// Command surface
// ---------------------------------------------------------------------------

/// `projects.cost_center.create` — `policy:manage`.
pub async fn create_cost_center(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CostCenterCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_COST_CENTER_CREATE,
        idempotency_key,
        serde_json::json!({ "code": spec.code, "name": spec.name }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let c = project::create_cost_center(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "cost_center": cost_center_json(&c) }),
                vec![bid(EFFECT_PROJECT, c.cost_center_id)],
                vec![effect(
                    "PROJ_COST_CENTER",
                    "cost_center:0".into(),
                    None,
                    Some(c.cost_center_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.project.create` — `policy:manage`.
pub async fn create_project(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ProjectCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_PROJECT_CREATE,
        idempotency_key,
        serde_json::json!({ "code": spec.code, "name": spec.name }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let p = project::create(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "project": project_json(&p) }),
                vec![bid(EFFECT_PROJECT, p.project_id)],
                vec![effect(
                    EFFECT_PROJECT,
                    "project:0".into(),
                    p.book_id,
                    Some(p.project_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.project.transition` — `policy:manage`.
pub async fn transition_project(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ProjectTransitionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_PROJECT_TRANSITION,
        idempotency_key,
        serde_json::json!({
            "project_id": spec.project_id.to_string(),
            "transition": spec.transition,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let p = project::transition(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "project": project_json(&p) }),
                vec![bid(EFFECT_PROJECT, p.project_id)],
                vec![effect(
                    EFFECT_PROJECT,
                    "project:0".into(),
                    p.book_id,
                    Some(p.project_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.milestone.create` — `policy:manage`.
pub async fn create_milestone(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MilestoneCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_MILESTONE_CREATE,
        idempotency_key,
        serde_json::json!({
            "project_id": spec.project_id.to_string(),
            "seq": spec.seq,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let m = project::create_milestone(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "milestone": milestone_json(&m) }),
                vec![bid("PROJ_MILESTONE", m.milestone_id)],
                vec![effect(
                    "PROJ_MILESTONE",
                    "milestone:0".into(),
                    None,
                    Some(m.milestone_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.milestone.transition` — `policy:manage`.
pub async fn transition_milestone(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: MilestoneTransitionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_MILESTONE_TRANSITION,
        idempotency_key,
        serde_json::json!({
            "milestone_id": spec.milestone_id.to_string(),
            "transition": spec.transition,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let m = project::transition_milestone(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "milestone": milestone_json(&m) }),
                vec![bid("PROJ_MILESTONE", m.milestone_id)],
                vec![effect(
                    "PROJ_MILESTONE",
                    "milestone:0".into(),
                    None,
                    Some(m.milestone_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.budget.create` — `policy:manage`.
pub async fn create_budget(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: BudgetCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_BUDGET_CREATE,
        idempotency_key,
        serde_json::json!({
            "project_id": spec.project_id.to_string(),
            "name": spec.name,
            "enforcement": spec.enforcement,
            "limit_amount": crate::render::format_money(&spec.limit_amount),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let b = budgets::create(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "budget": budget_json(&b) }),
                vec![bid(EFFECT_BUDGET, b.budget_id)],
                vec![effect(
                    EFFECT_BUDGET,
                    "budget:0".into(),
                    None,
                    Some(b.budget_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.budget.close` — `policy:manage`.
pub async fn close_budget(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: BudgetTransitionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_BUDGET_CLOSE,
        idempotency_key,
        serde_json::json!({ "budget_id": spec.budget_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let b = budgets::close(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "budget": budget_json(&b) }),
                vec![bid(EFFECT_BUDGET, b.budget_id)],
                vec![effect(
                    EFFECT_BUDGET,
                    "budget:0".into(),
                    None,
                    Some(b.budget_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.commitment.create` — `bill:draft`.
pub async fn create_commitment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CommitmentCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_COMMITMENT_CREATE,
        idempotency_key,
        serde_json::json!({
            "project_id": spec.project_id.to_string(),
            "amount": crate::render::format_money(&spec.amount),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let c = commitments::create(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "commitment": commitment_json(&c) }),
                vec![bid(EFFECT_COMMITMENT, c.commitment_id)],
                vec![effect(
                    EFFECT_COMMITMENT,
                    "commitment:0".into(),
                    None,
                    Some(c.commitment_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.commitment.submit` — `bill:draft`.
pub async fn submit_commitment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CommitmentTransitionSpec,
) -> Result<Execution, ProjectsError> {
    commitment_transition_cmd(
        registry,
        ctx,
        idempotency_key,
        spec,
        OP_COMMITMENT_SUBMIT,
        capability::BILL_DRAFT,
    )
    .await
}

/// `projects.commitment.commit` — `bill:approve` (draws the budget).
pub async fn commit_commitment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CommitmentTransitionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_COMMITMENT_COMMIT,
        idempotency_key,
        serde_json::json!({ "commitment_id": spec.commitment_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let verdict = commitments::commit(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            match verdict {
                commitments::CommitVerdict::Denied {
                    commitment,
                    remaining,
                    work_item_id,
                } => Ok(uow::recorded(
                    OutcomeKind::Denied,
                    "INSUFFICIENT_RESIDUAL",
                    "hard budget shortfall",
                    serde_json::json!({
                        "commitment": commitment_json(&commitment),
                        "remaining": crate::render::format_money(&remaining),
                        "work_item_id": work_item_id.to_string(),
                    }),
                )),
                commitments::CommitVerdict::Committed(c) => Ok(uow::succeeded(
                    serde_json::json!({ "commitment": commitment_json(&c) }),
                    vec![bid(EFFECT_COMMITMENT, c.commitment_id)],
                    vec![effect(
                        EFFECT_COMMITMENT,
                        "commitment:0".into(),
                        None,
                        Some(c.commitment_id.to_string()),
                    )],
                )),
            }
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.commitment.consume` — `bill:approve`.
pub async fn consume_commitment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CommitmentConsumeSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_COMMITMENT_CONSUME,
        idempotency_key,
        serde_json::json!({
            "commitment_id": spec.commitment_id.to_string(),
            "amount": crate::render::format_money(&spec.amount),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let c = commitments::consume(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "commitment": commitment_json(&c) }),
                vec![bid(EFFECT_COMMITMENT, c.commitment_id)],
                vec![effect(
                    EFFECT_COMMITMENT,
                    "commitment:0".into(),
                    None,
                    Some(c.commitment_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.commitment.release` — `bill:approve`.
pub async fn release_commitment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CommitmentReleaseSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_COMMITMENT_RELEASE,
        idempotency_key,
        serde_json::json!({ "commitment_id": spec.commitment_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let c = commitments::release(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "commitment": commitment_json(&c) }),
                vec![bid(EFFECT_COMMITMENT, c.commitment_id)],
                vec![effect(
                    EFFECT_COMMITMENT,
                    "commitment:0".into(),
                    None,
                    Some(c.commitment_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.commitment.cancel` — `bill:draft`.
pub async fn cancel_commitment(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CommitmentTransitionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_COMMITMENT_CANCEL,
        idempotency_key,
        serde_json::json!({ "commitment_id": spec.commitment_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let c = commitments::cancel(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "commitment": commitment_json(&c) }),
                vec![bid(EFFECT_COMMITMENT, c.commitment_id)],
                vec![effect(
                    EFFECT_COMMITMENT,
                    "commitment:0".into(),
                    None,
                    Some(c.commitment_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

async fn commitment_transition_cmd(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CommitmentTransitionSpec,
    op: &'static str,
    cap: &str,
) -> Result<Execution, ProjectsError> {
    require(ctx, cap)?;
    let env = envelope(
        ctx,
        op,
        idempotency_key,
        serde_json::json!({ "commitment_id": spec.commitment_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let c = commitments::submit(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "commitment": commitment_json(&c) }),
                vec![bid(EFFECT_COMMITMENT, c.commitment_id)],
                vec![effect(
                    EFFECT_COMMITMENT,
                    "commitment:0".into(),
                    None,
                    Some(c.commitment_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.time.create` — `bill:draft`. Writes NO money.
pub async fn create_time(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TimeEntryCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_TIME_CREATE,
        idempotency_key,
        serde_json::json!({
            "project_id": spec.project_id.to_string(),
            "worker_principal_id": spec.worker_principal_id.to_string(),
            "rate_key": spec.rate_key,
            "work_date": spec.work_date.to_db_string(),
            "hours": spec.hours.to_string(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let e = entries::create_time(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "time_entry": time_entry_json(&e) }),
                vec![bid(EFFECT_TIME, e.time_entry_id)],
                vec![effect(
                    EFFECT_TIME,
                    "time:0".into(),
                    None,
                    Some(e.time_entry_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.time.price` — `journal:adjust` (attaches money under an
/// APPROVED rate version; write-once).
pub async fn price_time(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TimeEntryPriceSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_TIME_PRICE,
        idempotency_key,
        serde_json::json!({ "time_entry_id": spec.time_entry_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let e = entries::price_time(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "time_entry": time_entry_json(&e) }),
                vec![bid(EFFECT_TIME, e.time_entry_id)],
                vec![effect(
                    EFFECT_TIME,
                    "time:0".into(),
                    None,
                    Some(e.time_entry_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.time.transition` — `bill:approve`.
pub async fn transition_time(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TimeEntryTransitionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_TIME_TRANSITION,
        idempotency_key,
        serde_json::json!({
            "time_entry_id": spec.time_entry_id.to_string(),
            "transition": spec.transition,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let e = entries::transition_time(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "time_entry": time_entry_json(&e) }),
                vec![bid(EFFECT_TIME, e.time_entry_id)],
                vec![effect(
                    EFFECT_TIME,
                    "time:0".into(),
                    None,
                    Some(e.time_entry_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.entry.mark_billed` — downstream billing hook, `invoice:issue`.
pub async fn mark_billed(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: EntryBillingSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::INVOICE_ISSUE)?;
    let env = envelope(
        ctx,
        OP_ENTRY_MARK_BILLED,
        idempotency_key,
        serde_json::json!({
            "entry_kind": spec.entry_kind,
            "entry_id": spec.entry_id.to_string(),
            "billed_ref": spec.billed_ref,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            entries::mark_billed(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "billed": true }),
                vec![bid(EFFECT_TIME, spec.entry_id)],
                vec![effect(
                    EFFECT_TIME,
                    "billed:0".into(),
                    None,
                    Some(spec.entry_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.cost.create` — `bill:draft`.
pub async fn create_cost(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CostEntryCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_COST_CREATE,
        idempotency_key,
        serde_json::json!({
            "project_id": spec.project_id.to_string(),
            "amount": crate::render::format_money(&spec.amount),
            "dedupe_key": spec.dedupe_key,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let e = entries::create_cost(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "cost_entry": cost_entry_json(&e) }),
                vec![bid(EFFECT_COST, e.cost_entry_id)],
                vec![effect(
                    EFFECT_COST,
                    "cost:0".into(),
                    None,
                    Some(e.cost_entry_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.cost.transition` — `bill:approve`.
pub async fn transition_cost(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CostEntryTransitionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_APPROVE)?;
    let env = envelope(
        ctx,
        OP_COST_TRANSITION,
        idempotency_key,
        serde_json::json!({
            "cost_entry_id": spec.cost_entry_id.to_string(),
            "transition": spec.transition,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let e = entries::transition_cost(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "cost_entry": cost_entry_json(&e) }),
                vec![bid(EFFECT_COST, e.cost_entry_id)],
                vec![effect(
                    EFFECT_COST,
                    "cost:0".into(),
                    None,
                    Some(e.cost_entry_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.rate_profile.create` — `policy:manage`.
pub async fn create_rate_profile(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RateProfileCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_RATE_PROFILE_CREATE,
        idempotency_key,
        serde_json::json!({ "name": spec.name, "currency": spec.currency }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let p = rates::create_profile(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "rate_profile": rate_profile_json(&p) }),
                vec![bid(EFFECT_RATE, p.rate_profile_id)],
                vec![effect(
                    EFFECT_RATE,
                    "rate_profile:0".into(),
                    None,
                    Some(p.rate_profile_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.rate_profile.retire` — `policy:manage`.
pub async fn retire_rate_profile(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    rate_profile_id: Uuid,
    expected_version: i64,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_RATE_PROFILE_RETIRE,
        idempotency_key,
        serde_json::json!({ "rate_profile_id": rate_profile_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let p =
                rates::retire_profile(tx, &inv.context, &inv, &rate_profile_id, expected_version)
                    .await
                    .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "rate_profile": rate_profile_json(&p) }),
                vec![bid(EFFECT_RATE, p.rate_profile_id)],
                vec![effect(
                    EFFECT_RATE,
                    "rate_profile:0".into(),
                    None,
                    Some(p.rate_profile_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.rate_version.create` — `policy:manage`.
pub async fn create_rate_version(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RateVersionCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_RATE_VERSION_CREATE,
        idempotency_key,
        serde_json::json!({
            "rate_profile_id": spec.rate_profile_id.to_string(),
            "effective_from": spec.effective_from.to_db_string(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let v = rates::create_version(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "rate_version": rate_version_json(&v) }),
                vec![bid(EFFECT_RATE, v.rate_version_id)],
                vec![effect(
                    EFFECT_RATE,
                    "rate_version:0".into(),
                    None,
                    Some(v.rate_version_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.rate_version.transition` — `policy:manage` (APPROVE
/// enforces the APPROVED-window non-overlap rule).
pub async fn transition_rate_version(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RateVersionTransitionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_RATE_VERSION_TRANSITION,
        idempotency_key,
        serde_json::json!({
            "rate_version_id": spec.rate_version_id.to_string(),
            "transition": spec.transition,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let v = rates::transition_version(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "rate_version": rate_version_json(&v) }),
                vec![bid(EFFECT_RATE, v.rate_version_id)],
                vec![effect(
                    EFFECT_RATE,
                    "rate_version:0".into(),
                    None,
                    Some(v.rate_version_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.create` — `policy:manage`.
pub async fn create_template(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TemplateCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_TEMPLATE_CREATE,
        idempotency_key,
        serde_json::json!({ "code": spec.code, "frequency": spec.frequency }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let t = recurring::create_template(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "template": template_json(&t) }),
                vec![bid(EFFECT_TEMPLATE, t.template_id)],
                vec![effect(
                    EFFECT_TEMPLATE,
                    "template:0".into(),
                    Some(t.book_id),
                    Some(t.template_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.transition` — `policy:manage`.
pub async fn transition_template(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TemplateTransitionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_TEMPLATE_TRANSITION,
        idempotency_key,
        serde_json::json!({
            "template_id": spec.template_id.to_string(),
            "transition": spec.transition,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let t = recurring::transition_template(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "template": template_json(&t) }),
                vec![bid(EFFECT_TEMPLATE, t.template_id)],
                vec![effect(
                    EFFECT_TEMPLATE,
                    "template:0".into(),
                    Some(t.book_id),
                    Some(t.template_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.add_version` — `policy:manage` (prospective).
pub async fn add_template_version(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TemplateVersionSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_TEMPLATE_VERSION,
        idempotency_key,
        serde_json::json!({
            "template_id": spec.template_id.to_string(),
            "effective_from": spec.effective_from.to_db_string(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let v = recurring::add_version(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "template_version": template_version_json(&v) }),
                vec![bid(EFFECT_TEMPLATE, v.template_id)],
                vec![effect(
                    EFFECT_TEMPLATE,
                    "template:0".into(),
                    None,
                    Some(v.template_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.cancel` — `policy:manage` (IMMEDIATE |
/// PERIOD_END effective-time rule).
pub async fn cancel_template(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TemplateCancelSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_TEMPLATE_CANCEL,
        idempotency_key,
        serde_json::json!({
            "template_id": spec.template_id.to_string(),
            "effective": spec.effective,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let t = recurring::cancel_template(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "template": template_json(&t) }),
                vec![bid(EFFECT_TEMPLATE, t.template_id)],
                vec![effect(
                    EFFECT_TEMPLATE,
                    "template:0".into(),
                    Some(t.book_id),
                    Some(t.template_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.renew` — `policy:manage` (MANUAL renewal only).
pub async fn renew_template(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TemplateRenewSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_TEMPLATE_RENEW,
        idempotency_key,
        serde_json::json!({ "template_id": spec.template_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let t = recurring::renew_template(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "template": template_json(&t) }),
                vec![bid(EFFECT_TEMPLATE, t.template_id)],
                vec![effect(
                    EFFECT_TEMPLATE,
                    "template:0".into(),
                    Some(t.book_id),
                    Some(t.template_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.scan` — `policy:manage`. Materializes PENDING
/// occurrences up to `as_of` and enqueues generation jobs.
pub async fn scan_recurring(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: RecurringScanSpec,
) -> Result<Execution, ProjectsError> {
    // The worker is enrolled as DATA_ENTRY and holds no `policy:manage`. What it
    // does here is draft what a person who does hold it already set up.
    if ctx.channel() == RequestChannel::Worker {
        require_any(ctx, &[capability::INVOICE_DRAFT, capability::BILL_DRAFT])?;
    } else {
        require(ctx, capability::POLICY_MANAGE)?;
    }
    let env = envelope(
        ctx,
        OP_RECURRING_SCAN,
        idempotency_key,
        serde_json::json!({ "as_of": spec.as_of.to_db_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = recurring::scan(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "templates_scanned": out.templates_scanned,
                    "occurrences_materialized": out.occurrences_materialized,
                    "jobs_enqueued": out.jobs_enqueued,
                }),
                vec![],
                vec![effect(
                    EFFECT_JOB,
                    format!("scan:{}", spec.as_of.to_db_string()),
                    None,
                    None,
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.generate` — manual/repair generation of one
/// occurrence. `invoice:draft` or `bill:draft` (side-keyed).
pub async fn generate_occurrence_cmd(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: OccurrenceGenerateSpec,
) -> Result<Execution, ProjectsError> {
    require_any(ctx, &[capability::INVOICE_DRAFT, capability::BILL_DRAFT])?;
    let env = envelope(
        ctx,
        OP_OCCURRENCE_GENERATE,
        idempotency_key,
        serde_json::json!({
            "template_id": spec.template_id.to_string(),
            "occurrence_key": opt_s(&spec.occurrence_key),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = recurring::generate_command(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            let mut effects = vec![effect(
                EFFECT_OCCURRENCE,
                "occurrence:0".into(),
                None,
                Some(out.occurrence.occurrence_id.to_string()),
            )];
            if let Some(h) = out.occurrence.draft_header_id {
                effects.push(effect(
                    EFFECT_DRAFT,
                    format!("draft:{h}"),
                    None,
                    Some(h.to_string()),
                ));
            }
            if let Some(a) = out.occurrence.approval_id {
                effects.push(effect(
                    EFFECT_APPROVAL,
                    format!("approval:{a}"),
                    None,
                    Some(a.to_string()),
                ));
            }
            Ok(uow::succeeded(
                serde_json::json!({
                    "occurrence": occurrence_json(&out.occurrence),
                    "converged": out.converged,
                }),
                vec![bid(EFFECT_OCCURRENCE, out.occurrence.occurrence_id)],
                effects,
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.repair` — `policy:manage`. FAILED → PENDING +
/// job re-enqueue.
pub async fn repair_occurrence(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: OccurrenceRepairSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_OCCURRENCE_REPAIR,
        idempotency_key,
        serde_json::json!({
            "template_id": spec.template_id.to_string(),
            "occurrence_key": spec.occurrence_key,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let o = recurring::repair_occurrence(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "occurrence": occurrence_json(&o) }),
                vec![bid(EFFECT_OCCURRENCE, o.occurrence_id)],
                vec![effect(
                    EFFECT_OCCURRENCE,
                    "occurrence:0".into(),
                    None,
                    Some(o.occurrence_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.recurring.usage` — `bill:draft`. METERED usage recording.
pub async fn record_usage(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: UsageRecordSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::BILL_DRAFT)?;
    let env = envelope(
        ctx,
        OP_USAGE_RECORD,
        idempotency_key,
        serde_json::json!({
            "template_id": spec.template_id.to_string(),
            "period_key": spec.period_key,
            "usage_key": spec.usage_key,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let u = recurring::record_usage(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "usage_id": u.usage_id.to_string(),
                    "quantity": u.quantity.to_string(),
                }),
                vec![bid("PROJ_RECUR_USAGE", u.usage_id)],
                vec![effect(
                    "PROJ_RECUR_USAGE",
                    "usage:0".into(),
                    None,
                    Some(u.usage_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.wip_policy.create` — `policy:manage`.
pub async fn create_wip_policy(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: WipPolicyCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_WIP_POLICY_CREATE,
        idempotency_key,
        serde_json::json!({ "code": spec.code, "method": spec.method }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let p = wip::create_policy(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "wip_policy": wip_policy_json(&p) }),
                vec![bid(EFFECT_WIP, p.policy_id)],
                vec![effect(
                    EFFECT_WIP,
                    "wip_policy:0".into(),
                    None,
                    Some(p.policy_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.wip_policy.retire` — `policy:manage`.
pub async fn retire_wip_policy(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    policy_id: Uuid,
    expected_version: i64,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_WIP_POLICY_RETIRE,
        idempotency_key,
        serde_json::json!({ "policy_id": policy_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let p = wip::retire_policy(tx, &inv.context, &inv, &policy_id, expected_version)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "wip_policy": wip_policy_json(&p) }),
                vec![bid(EFFECT_WIP, p.policy_id)],
                vec![effect(
                    EFFECT_WIP,
                    "wip_policy:0".into(),
                    None,
                    Some(p.policy_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.wip.evaluate` — `journal:adjust`. A labeled computation
/// row, never a posting.
pub async fn evaluate_wip(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: WipEvaluateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_WIP_EVALUATE,
        idempotency_key,
        serde_json::json!({
            "project_id": spec.project_id.to_string(),
            "as_of": spec.as_of.to_db_string(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let e = wip::evaluate(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "evaluation": wip_evaluation_json(&e) }),
                vec![bid(EFFECT_WIP, e.evaluation_id)],
                vec![effect(
                    EFFECT_WIP,
                    "wip_eval:0".into(),
                    None,
                    Some(e.evaluation_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.wip.recognize.request` — `journal:adjust`; requests the
/// bound approval over an evaluation.
pub async fn request_wip_recognition(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    evaluation_id: Uuid,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_WIP_RECOGNIZE_REQUEST,
        idempotency_key,
        serde_json::json!({ "evaluation_id": evaluation_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let e = super::rows::get_wip_evaluation(tx, &inv.context.entity_id(), &evaluation_id)
                .await
                .map_err(ProjectsError::into_command)?
                .ok_or_else(|| {
                    ProjectsError::not_found("wip_evaluation", evaluation_id).into_command()
                })?;
            let outcome = wip::request_recognition(tx, &inv.context, &e)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "approval_id": outcome.approval.approval_id.to_string(),
                    "work_item_id": opt_u(outcome.work_item_id),
                }),
                vec![bid(EFFECT_APPROVAL, outcome.approval.approval_id)],
                vec![effect(
                    EFFECT_APPROVAL,
                    "approval:0".into(),
                    inv.context.book_id(),
                    Some(outcome.approval.approval_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.wip.recognize` — `journal:adjust`; binds the approval and
/// records the RECOGNITION label row (never a journal).
pub async fn recognize_wip(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: WipRecognizeSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_WIP_RECOGNIZE,
        idempotency_key,
        serde_json::json!({
            "project_id": spec.project_id.to_string(),
            "as_of": spec.as_of.to_db_string(),
            "approval_id": spec.approval_id.to_string(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let e = wip::recognize(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "recognition": wip_evaluation_json(&e) }),
                vec![bid(EFFECT_WIP, e.evaluation_id)],
                vec![effect(
                    EFFECT_WIP,
                    "wip_recog:0".into(),
                    None,
                    Some(e.evaluation_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.driver.create` — `policy:manage`.
pub async fn create_driver(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DriverCreateSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_DRIVER_CREATE,
        idempotency_key,
        serde_json::json!({ "code": spec.code, "name": spec.name }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let d = allocations::create_driver(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "driver": driver_json(&d) }),
                vec![bid(EFFECT_ALLOCATION, d.driver_id)],
                vec![effect(
                    EFFECT_ALLOCATION,
                    "driver:0".into(),
                    None,
                    Some(d.driver_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.driver.retire` — `policy:manage`.
pub async fn retire_driver(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    driver_id: Uuid,
    expected_version: i64,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::POLICY_MANAGE)?;
    let env = envelope(
        ctx,
        OP_DRIVER_RETIRE,
        idempotency_key,
        serde_json::json!({ "driver_id": driver_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let d =
                allocations::retire_driver(tx, &inv.context, &inv, &driver_id, expected_version)
                    .await
                    .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "driver": driver_json(&d) }),
                vec![bid(EFFECT_ALLOCATION, d.driver_id)],
                vec![effect(
                    EFFECT_ALLOCATION,
                    "driver:0".into(),
                    None,
                    Some(d.driver_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.allocation.run` — `journal:adjust`. Exact, deduped per
/// (driver, source_ref).
pub async fn run_allocation(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AllocationRunSpec,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::JOURNAL_ADJUST)?;
    let env = envelope(
        ctx,
        OP_ALLOCATION_RUN,
        idempotency_key,
        serde_json::json!({
            "driver_id": spec.driver_id.to_string(),
            "source_ref": spec.source_ref,
            "pool_amount": crate::render::format_money(&spec.pool_amount),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (a, lines) = allocations::run(tx, &inv.context, &inv, &spec)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "allocation": allocation_json(&a, &lines) }),
                vec![bid(EFFECT_ALLOCATION, a.allocation_id)],
                vec![effect(
                    EFFECT_ALLOCATION,
                    "allocation:0".into(),
                    None,
                    Some(a.allocation_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.pnl` — `report:export`. The labeled aggregate projection.
pub async fn project_pnl(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    project_id: Uuid,
    as_of: crate::finance::context::AccountingDate,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::REPORT_EXPORT)?;
    let env = envelope(
        ctx,
        OP_PNL,
        idempotency_key,
        serde_json::json!({
            "project_id": project_id.to_string(),
            "as_of": as_of.to_db_string(),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let p = pnl::project_pnl(tx, &inv.context, &inv, &project_id, &as_of)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({ "pnl": pnl_json(&p) }),
                vec![bid(EFFECT_PROJECT, p.project_id)],
                vec![],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// `projects.pnl.worker` — `audit:read`. Per-worker detail; privacy
/// gate — aggregated reporting never exposes worker ids.
pub async fn worker_breakdown(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    project_id: Uuid,
) -> Result<Execution, ProjectsError> {
    require(ctx, capability::AUDIT_READ)?;
    let env = envelope(
        ctx,
        OP_PNL_WORKER,
        idempotency_key,
        serde_json::json!({ "project_id": project_id.to_string() }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let rows = pnl::worker_breakdown(tx, &inv.context, &inv, &project_id)
                .await
                .map_err(ProjectsError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "workers": rows.iter().map(|(pid, kind, hours, value)| {
                        serde_json::json!({
                            "worker_principal_id": pid.to_string(),
                            "worker_kind": kind,
                            "hours": hours.to_string(),
                            "priced_value": money(value),
                        })
                    }).collect::<Vec<_>>(),
                }),
                vec![bid(EFFECT_PROJECT, project_id)],
                vec![],
            ))
        })
    })
    .await
    .map_err(ProjectsError::from)
}

/// Register the lane's durable job handlers. Called by the controller
/// when wiring the shared `jobs::Registry` (see registration.md).
pub fn register_jobs(
    registry: &mut crate::finance::jobs::worker::Registry,
    ctx: ResolvedExecutionContext,
) {
    registry.register(
        recurring::GENERATE_HANDLER,
        recurring::GENERATE_HANDLER_VERSION,
        std::sync::Arc::new(RecurringGenerateHandler::new(ctx)),
    );
}
