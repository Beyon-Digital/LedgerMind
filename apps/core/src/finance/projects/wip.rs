//! WIP — gated specialist functions. **Never "billable = revenue"**:
//! a WIP *evaluation* is a labeled computation row (the bounded v1
//! `AT_COST` method: `wip = max(0, approved_cost + priced_billable_time
//! − billed)` — cost valuation only, no revenue uplift), and a
//! *recognition* is a separate labeled row that binds a P10 approval to
//! an evaluation. Neither row is a ledger posting.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest::{payload_digest, PayloadView};
use crate::finance::commands::uow::Invocation;
use crate::finance::workflow::approval;
use crate::finance::workflow::types::{NewApproval, ObservedFacts};

use super::digest;
use super::error::ProjectsError;
use super::rows;
use super::rowutil::stmt;
use super::types::*;

/// `projects.wip_policy.create` — the next version of a policy code
/// (born ACTIVE; retire via `retire_policy`). `AT_COST` is the only v1
/// method.
pub async fn create_policy(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &WipPolicyCreateSpec,
) -> Result<WipPolicy, ProjectsError> {
    let code = spec.code.trim().to_string();
    if code.is_empty() || code.len() > 64 {
        return Err(ProjectsError::forbidden("wip_policy_code_invalid"));
    }
    let name = spec.name.trim().to_string();
    if name.is_empty() || name.len() > 255 {
        return Err(ProjectsError::forbidden("wip_policy_name_invalid"));
    }
    let method = WipMethod::parse(&spec.method)
        .ok_or_else(|| ProjectsError::forbidden("wip_method_invalid"))?;
    let v = tx
        .query_one(stmt(
            "SELECT (COALESCE(MAX(version_no), 0) + 1)::text AS v \
             FROM proj_wip_policies WHERE entity_id = $1::uuid AND code = $2",
            vec![ctx.entity_id().to_string().into(), code.clone().into()],
        ))
        .await?
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
        .ok_or_else(|| ProjectsError::dependency("wip_version_seq"))?;
    let version_no: i32 = v
        .parse()
        .map_err(|_| ProjectsError::dependency("wip_version_seq_decode"))?;
    let policy = WipPolicy {
        policy_id: digest::wip_policy_identity(&ctx.entity_id(), &code, version_no),
        entity_id: ctx.entity_id(),
        code,
        name,
        version_no,
        method,
        lifecycle: PolicyLifecycle::Active,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    rows::insert_wip_policy(tx, &policy).await
}

/// `projects.wip_policy.retire` — ACTIVE → RETIRED (the capability gate
/// lives in the service layer).
pub async fn retire_policy(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    policy_id: &Uuid,
    expected_version: i64,
) -> Result<WipPolicy, ProjectsError> {
    let policy = rows::get_wip_policy(tx, &ctx.entity_id(), policy_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("wip_policy", policy_id))?;
    if policy.lifecycle != PolicyLifecycle::Active {
        return Err(ProjectsError::forbidden(format!(
            "wip_policy_not_active:{}",
            policy.lifecycle.as_str()
        )));
    }
    tx.execute(stmt(
        "UPDATE proj_wip_policies SET lifecycle = 'RETIRED', \
         row_version = row_version + 1 \
         WHERE policy_id = $1::uuid AND row_version = $2::bigint",
        vec![policy.policy_id.to_string().into(), expected_version.into()],
    ))
    .await?;
    rows::get_wip_policy(tx, &ctx.entity_id(), &policy.policy_id)
        .await?
        .ok_or_else(|| ProjectsError::dependency("wip_policy_reread"))
}

/// Compute the AT_COST valuation for a project at `as_of` — shared by
/// `evaluate` (persists the row) and the P&L projection (labels it).
pub async fn at_cost_valuation(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
    as_of: &crate::finance::context::AccountingDate,
) -> Result<(Decimal, Decimal, Decimal), ProjectsError> {
    let cost_entries = rows::approved_cost_total(tx, entity_id, project_id, Some(as_of)).await?;
    let time_cost = rows::priced_time_value(tx, entity_id, project_id, true, Some(as_of)).await?;
    let billed_cost = rows::billed_cost_total(tx, entity_id, project_id, Some(as_of)).await?;
    let billed_time = rows::billed_time_value(tx, entity_id, project_id, Some(as_of)).await?;
    let cost_total = cost_entries + time_cost;
    let billed_total = billed_cost + billed_time;
    Ok((
        cost_total,
        billed_total,
        (cost_total - billed_total).max(Decimal::ZERO),
    ))
}

/// `projects.wip.evaluate` — persist a labeled EVALUATION for a project
/// `as_of` under an ACTIVE policy. Idempotent per (project, kind,
/// as_of): the UNIQUE anchor returns the existing row for replays.
pub async fn evaluate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &WipEvaluateSpec,
) -> Result<WipEvaluation, ProjectsError> {
    let project = rows::get_project(tx, &ctx.entity_id(), &spec.project_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("project", spec.project_id))?;
    let policy = rows::get_wip_policy(tx, &ctx.entity_id(), &spec.policy_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("wip_policy", spec.policy_id))?;
    if policy.lifecycle != PolicyLifecycle::Active {
        return Err(ProjectsError::forbidden(format!(
            "wip_policy_not_active:{}",
            policy.lifecycle.as_str()
        )));
    }
    let (cost_total, billed_total, wip) =
        at_cost_valuation(tx, &ctx.entity_id(), &project.project_id, &spec.as_of).await?;
    let evaluation = WipEvaluation {
        evaluation_id: digest::wip_evaluation_identity(
            &spec.project_id,
            &spec.policy_id,
            WipEvaluationKind::Evaluation.as_str(),
            &spec.as_of.to_db_string(),
        ),
        entity_id: ctx.entity_id(),
        policy_id: policy.policy_id,
        policy_version_no: policy.version_no,
        project_id: spec.project_id,
        kind: WipEvaluationKind::Evaluation,
        as_of: spec.as_of,
        currency: project.currency.clone(),
        cost_total,
        billed_total,
        wip_amount: wip,
        recognizes_evaluation_id: None,
        approval_id: None,
        created_command_id: inv.command_id,
        created_at: None,
    };
    let (row, _inserted) = rows::insert_wip_evaluation(tx, &evaluation).await?;
    Ok(row)
}

/// `projects.wip.recognize.request` — request a bound P10 approval over
/// an evaluation's material (the intent side; the approval id is then
/// consumed by `recognize`).
pub async fn request_recognition(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    evaluation: &WipEvaluation,
) -> Result<approval::RequestOutcome, ProjectsError> {
    let payload = serde_json::json!({
        "evaluation_id": evaluation.evaluation_id.to_string(),
        "project_id": evaluation.project_id.to_string(),
        "policy_id": evaluation.policy_id.to_string(),
        "policy_version_no": evaluation.policy_version_no,
        "kind": evaluation.kind.as_str(),
        "as_of": evaluation.as_of.to_db_string(),
        "wip_amount": crate::render::format_money(&evaluation.wip_amount),
        "currency": evaluation.currency,
    });
    let no_refs = serde_json::json!([]);
    let bound_digest = payload_digest(&PayloadView {
        command_type: "projects.wip.recognize",
        contract_version: 1,
        entity_id: &ctx.entity_id(),
        book_id: ctx.book_id().as_ref(),
        target: None,
        source_refs: &no_refs,
        approval_id: None,
        policy_revision: None,
        payload: &payload,
    });
    approval::request(
        tx,
        ctx,
        &NewApproval {
            operation: "projects.wip.recognize".to_string(),
            contract_version: 1,
            bound_digest,
            source_kind: Some("WIP_EVALUATION".to_string()),
            source_id: Some(evaluation.evaluation_id.to_string()),
            source_version: Some(1),
            amount: Some(crate::render::format_money(&evaluation.wip_amount)),
            currency: Some(evaluation.currency.clone()),
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: serde_json::json!({
                "wip_policy_version_no": evaluation.policy_version_no,
            }),
            approver_spec: serde_json::json!({
                "kind": "capability",
                "capability": "journal:adjust",
                "quorum": 1
            }),
            ttl_secs: None,
            impact_preview: serde_json::json!({
                "wip_amount": crate::render::format_money(&evaluation.wip_amount),
                "cost_total": crate::render::format_money(&evaluation.cost_total),
                "billed_total": crate::render::format_money(&evaluation.billed_total),
            }),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: true,
            book_id: ctx.book_id(),
        },
    )
    .await
    .map_err(ProjectsError::from)
}

/// `projects.wip.recognize` — consume a bound approval and record a
/// RECOGNITION row pointing at the EVALUATION at `as_of`. A label row
/// only — the ledger posting (if any) belongs to a journal-side lane.
pub async fn recognize(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &WipRecognizeSpec,
) -> Result<WipEvaluation, ProjectsError> {
    let source = rows::get_wip_evaluation_at(
        tx,
        &ctx.entity_id(),
        &spec.project_id,
        WipEvaluationKind::Evaluation,
        &spec.as_of,
    )
    .await?
    .ok_or_else(|| ProjectsError::not_found("wip_evaluation", spec.as_of.to_db_string()))?;
    let policy = rows::get_wip_policy(tx, &ctx.entity_id(), &spec.policy_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("wip_policy", spec.policy_id))?;
    // The RECOGNITION rides a bound P10 approval: the digest recomputes
    // over the source evaluation's identity material, so a different
    // evaluation or a foreign approval can never satisfy the binding.
    let payload = serde_json::json!({
        "evaluation_id": source.evaluation_id.to_string(),
        "project_id": source.project_id.to_string(),
        "policy_id": source.policy_id.to_string(),
        "policy_version_no": source.policy_version_no,
        "kind": source.kind.as_str(),
        "as_of": source.as_of.to_db_string(),
        "wip_amount": crate::render::format_money(&source.wip_amount),
        "currency": source.currency,
    });
    let no_refs = serde_json::json!([]);
    let bound_digest = payload_digest(&PayloadView {
        command_type: "projects.wip.recognize",
        contract_version: 1,
        entity_id: &ctx.entity_id(),
        book_id: ctx.book_id().as_ref(),
        target: None,
        source_refs: &no_refs,
        approval_id: None,
        policy_revision: None,
        payload: &payload,
    });
    let approval = approval::verify_binding(
        tx,
        ctx,
        inv,
        &spec.approval_id,
        &bound_digest,
        &ObservedFacts {
            source_version: Some(1),
            beneficiary_revision: None,
        },
    )
    .await
    .map_err(ProjectsError::from)?;
    approval::consume_binding(tx, ctx, inv, &approval)
        .await
        .map_err(ProjectsError::from)?;
    let recognition = WipEvaluation {
        evaluation_id: digest::wip_evaluation_identity(
            &spec.project_id,
            &spec.policy_id,
            WipEvaluationKind::Recognition.as_str(),
            &spec.as_of.to_db_string(),
        ),
        entity_id: ctx.entity_id(),
        policy_id: spec.policy_id,
        policy_version_no: policy.version_no,
        project_id: spec.project_id,
        kind: WipEvaluationKind::Recognition,
        as_of: spec.as_of,
        currency: source.currency.clone(),
        cost_total: source.cost_total,
        billed_total: source.billed_total,
        wip_amount: source.wip_amount,
        recognizes_evaluation_id: Some(source.evaluation_id),
        approval_id: Some(spec.approval_id),
        created_command_id: inv.command_id,
        created_at: None,
    };
    let (row, _inserted) = rows::insert_wip_evaluation(tx, &recognition).await?;
    Ok(row)
}
