//! Commitment lifecycle — DRAFT → SUBMITTED → COMMITTED carries a
//! `available → COMMITTED` draw against the linked project budget. On a
//! `HARD` budget a draw that would take `remaining` negative returns
//! `INSUFFICIENT_RESIDUAL`: the commitment stays SUBMITTED, a
//! `BUDGET_DENIED` event and a required `projects.budget_shortfall`
//! WorkItem are recorded, and the service layer marks the command
//! DENIED. Partial `consume`/`release` move the live hold to
//! ACCRUED/RELEASED stages.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

use super::budgets;
use super::digest;
use super::error::ProjectsError;
use super::rows;
use super::types::*;

const SOURCE_KIND: &str = "PROJECT_COMMITMENT";

/// Raise (or dedupe onto) the required shortfall WorkItem for a parked
/// commitment.
async fn shortfall_work_item(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    commitment: &Commitment,
    budget_id: &Uuid,
    remaining: &Decimal,
) -> Result<Uuid, ProjectsError> {
    let (item, _deduped) = workitem::create(
        tx,
        ctx,
        &NewWorkItem {
            item_type: "projects.budget_shortfall".to_string(),
            book_id: ctx.book_id(),
            source_kind: Some(SOURCE_KIND.to_string()),
            source_id: Some(commitment.commitment_id.to_string()),
            source_version: Some(commitment.row_version),
            title_key: "projects.commitment.budget_shortfall".to_string(),
            safe_parameters: serde_json::json!({
                "commitment_id": commitment.commitment_id.to_string(),
                "budget_id": budget_id.to_string(),
                "requested": crate::render::format_money(&commitment.amount),
                "remaining": crate::render::format_money(remaining),
                "currency": commitment.currency,
            }),
            reason_code: Some("INSUFFICIENT_RESIDUAL".to_string()),
            priority: 50,
            due_at: None,
            queue: "projects".to_string(),
            available_actions: serde_json::json!(["retry_commit", "cancel"]),
            blocked_reasons: serde_json::json!([]),
            evidence_refs: serde_json::json!([]),
            required: true,
            dedupe_key: digest::budget_shortfall_key(&commitment.commitment_id),
        },
    )
    .await
    .map_err(ProjectsError::from)?;
    Ok(item.work_item_id)
}

async fn emit(
    tx: &DatabaseTransaction,
    commitment: &Commitment,
    kind: CommitmentEventKind,
    detail: serde_json::Value,
    command_id: &Uuid,
) -> Result<(), ProjectsError> {
    rows::insert_commitment_event(
        tx,
        &commitment.entity_id,
        &commitment.commitment_id,
        commitment.event_seq,
        kind,
        &detail,
        command_id,
        &digest::command_slot(
            command_id,
            &format!(
                "{}:{}:{}",
                commitment.commitment_id,
                kind.as_str(),
                commitment.event_seq
            ),
        ),
    )
    .await
}

/// `projects.commitment.create` — a DRAFT commitment; validates project
/// and (when bound) budget up front so a doomed draw can't be drafted.
pub async fn create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CommitmentCreateSpec,
) -> Result<Commitment, ProjectsError> {
    let project = rows::get_project(tx, &ctx.entity_id(), &spec.project_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("project", spec.project_id))?;
    if !matches!(
        project.lifecycle,
        ProjectLifecycle::Active | ProjectLifecycle::OnHold | ProjectLifecycle::Draft
    ) {
        return Err(ProjectsError::forbidden(format!(
            "project_terminal:{}",
            project.lifecycle.as_str()
        )));
    }
    crate::finance::context::CurrencyCode::parse(&spec.currency).map_err(ProjectsError::from)?;
    if spec.currency != project.currency {
        return Err(ProjectsError::forbidden(format!(
            "currency_mismatch:{}",
            project.currency
        )));
    }
    if spec.amount <= Decimal::ZERO {
        return Err(ProjectsError::forbidden("amount_nonpositive"));
    }
    let description = spec.description.trim().to_string();
    if description.is_empty() || description.len() > 512 {
        return Err(ProjectsError::forbidden("description_invalid"));
    }
    if let Some(budget_id) = spec.budget_id {
        let budget = rows::get_budget(tx, &ctx.entity_id(), &budget_id)
            .await?
            .ok_or_else(|| ProjectsError::not_found("proj_budgets", budget_id))?;
        if budget.project_id != spec.project_id {
            return Err(ProjectsError::forbidden("budget_project_mismatch"));
        }
        if budget.lifecycle != BudgetLifecycle::Active {
            return Err(ProjectsError::forbidden("budget_inactive"));
        }
        if budget.currency != spec.currency {
            return Err(ProjectsError::forbidden("budget_currency_mismatch"));
        }
    }
    let commitment = Commitment {
        commitment_id: digest::commitment_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        project_id: spec.project_id,
        budget_id: spec.budget_id,
        party_id: spec.party_id,
        description,
        currency: spec.currency.clone(),
        amount: spec.amount,
        committed_amount: Decimal::ZERO,
        consumed_amount: Decimal::ZERO,
        lifecycle: CommitmentLifecycle::Draft,
        approval_id: spec.approval_id,
        event_seq: 0,
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    let commitment = rows::insert_commitment(tx, &commitment).await?;
    // One event pairs with one row update (row_version + event_seq
    // advance together under the guard trigger).
    let commitment = rows::update_commitment(tx, &commitment, commitment.row_version).await?;
    emit(
        tx,
        &commitment,
        CommitmentEventKind::Created,
        serde_json::json!({
            "amount": crate::render::format_money(&commitment.amount),
            "currency": commitment.currency,
            "budget_id": commitment.budget_id.map(|v| v.to_string()),
        }),
        &inv.command_id,
    )
    .await?;
    Ok(commitment)
}

/// `projects.commitment.submit` — DRAFT → SUBMITTED.
pub async fn submit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CommitmentTransitionSpec,
) -> Result<Commitment, ProjectsError> {
    let mut c = rows::get_commitment_for_update(tx, &ctx.entity_id(), &spec.commitment_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("commitment", spec.commitment_id))?;
    if c.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "commitment",
            spec.commitment_id,
        ));
    }
    if c.lifecycle != CommitmentLifecycle::Draft {
        return Err(ProjectsError::forbidden(format!(
            "commitment_not_draft:{}",
            c.lifecycle.as_str()
        )));
    }
    c.lifecycle = CommitmentLifecycle::Submitted;
    let updated = rows::update_commitment(tx, &c, spec.expected_version).await?;
    emit(
        tx,
        &updated,
        CommitmentEventKind::Submitted,
        serde_json::json!({}),
        &inv.command_id,
    )
    .await?;
    Ok(updated)
}

/// `projects.commitment.commit` — SUBMITTED → COMMITTED, drawing
/// `available → COMMITTED` on the bound budget. Hard-limit shortfall:
/// stays SUBMITTED + BUDGET_DENIED + required WorkItem + denial.
/// The commit verdict: the hold landed, or the HARD budget denied it —
/// a recorded denial (event + shortfall WorkItem persist), not an error.
pub enum CommitVerdict {
    Committed(Commitment),
    Denied {
        commitment: Commitment,
        remaining: Decimal,
        work_item_id: Uuid,
    },
}

pub async fn commit(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CommitmentTransitionSpec,
) -> Result<CommitVerdict, ProjectsError> {
    let mut c = rows::get_commitment_for_update(tx, &ctx.entity_id(), &spec.commitment_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("commitment", spec.commitment_id))?;
    if c.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "commitment",
            spec.commitment_id,
        ));
    }
    if c.lifecycle != CommitmentLifecycle::Submitted {
        return Err(ProjectsError::forbidden(format!(
            "commitment_not_submitted:{}",
            c.lifecycle.as_str()
        )));
    }
    if let Some(budget_id) = c.budget_id {
        let draw = budgets::commit(
            tx,
            &ctx.entity_id(),
            &budget_id,
            c.amount,
            &c.currency,
            &c.commitment_id,
            &inv.command_id,
        )
        .await;
        if let Err(err) = draw {
            if err.code() == "INSUFFICIENT_RESIDUAL" {
                let remaining = rows::get_budget(tx, &ctx.entity_id(), &budget_id)
                    .await?
                    .map(|b| b.remaining())
                    .unwrap_or(Decimal::ZERO);
                let item_id = shortfall_work_item(tx, ctx, &c, &budget_id, &remaining).await?;
                let updated = rows::update_commitment(tx, &c, spec.expected_version).await?;
                emit(
                    tx,
                    &updated,
                    CommitmentEventKind::BudgetDenied,
                    serde_json::json!({
                        "budget_id": budget_id.to_string(),
                        "remaining": crate::render::format_money(&remaining),
                        "work_item_id": item_id.to_string(),
                    }),
                    &inv.command_id,
                )
                .await?;
                return Ok(CommitVerdict::Denied {
                    commitment: c,
                    remaining,
                    work_item_id: item_id,
                });
            }
            return Err(err);
        }
    }
    c.committed_amount = c.amount;
    c.lifecycle = CommitmentLifecycle::Committed;
    let updated = rows::update_commitment(tx, &c, spec.expected_version).await?;
    emit(
        tx,
        &updated,
        CommitmentEventKind::Committed,
        serde_json::json!({
            "amount": crate::render::format_money(&c.amount),
        }),
        &inv.command_id,
    )
    .await?;
    Ok(CommitVerdict::Committed(updated))
}

/// `projects.commitment.consume` — move part of the live hold to
/// ACCRUED (COMMITTED → ACCRUED on the budget). `consumed_amount` is
/// cumulative; the live hold `committed_amount` drains.
pub async fn consume(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CommitmentConsumeSpec,
) -> Result<Commitment, ProjectsError> {
    let mut c = rows::get_commitment_for_update(tx, &ctx.entity_id(), &spec.commitment_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("commitment", spec.commitment_id))?;
    if c.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "commitment",
            spec.commitment_id,
        ));
    }
    if !matches!(
        c.lifecycle,
        CommitmentLifecycle::Committed | CommitmentLifecycle::PartiallyConsumed
    ) {
        return Err(ProjectsError::forbidden(format!(
            "commitment_not_consumable:{}",
            c.lifecycle.as_str()
        )));
    }
    if spec.amount <= Decimal::ZERO || spec.amount > c.committed_amount {
        return Err(ProjectsError::insufficient_residual(format!(
            "commitment_hold:{}<{}",
            crate::render::format_money(&c.committed_amount),
            crate::render::format_money(&spec.amount),
        )));
    }
    if let Some(budget_id) = c.budget_id {
        budgets::accrue(
            tx,
            &ctx.entity_id(),
            &budget_id,
            spec.amount,
            &c.currency,
            &c.commitment_id,
            &inv.command_id,
        )
        .await?;
    }
    c.committed_amount -= spec.amount;
    c.consumed_amount += spec.amount;
    c.lifecycle = if c.committed_amount.is_zero() {
        CommitmentLifecycle::Consumed
    } else {
        CommitmentLifecycle::PartiallyConsumed
    };
    let updated = rows::update_commitment(tx, &c, spec.expected_version).await?;
    emit(
        tx,
        &updated,
        CommitmentEventKind::Consumed,
        serde_json::json!({
            "amount": crate::render::format_money(&spec.amount),
            "consumed_total": crate::render::format_money(&c.consumed_amount),
        }),
        &inv.command_id,
    )
    .await?;
    Ok(updated)
}

/// `projects.commitment.release` — drain part/all of the live hold back
/// to headroom (COMMITTED → RELEASED on the budget).
pub async fn release(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CommitmentReleaseSpec,
) -> Result<Commitment, ProjectsError> {
    let mut c = rows::get_commitment_for_update(tx, &ctx.entity_id(), &spec.commitment_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("commitment", spec.commitment_id))?;
    if c.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "commitment",
            spec.commitment_id,
        ));
    }
    if !matches!(
        c.lifecycle,
        CommitmentLifecycle::Committed | CommitmentLifecycle::PartiallyConsumed
    ) {
        return Err(ProjectsError::forbidden(format!(
            "commitment_not_releasable:{}",
            c.lifecycle.as_str()
        )));
    }
    let amount = spec.amount.unwrap_or(c.committed_amount);
    if amount <= Decimal::ZERO || amount > c.committed_amount {
        return Err(ProjectsError::insufficient_residual(format!(
            "commitment_hold:{}<{}",
            crate::render::format_money(&c.committed_amount),
            crate::render::format_money(&amount),
        )));
    }
    if let Some(budget_id) = c.budget_id {
        budgets::release(
            tx,
            &ctx.entity_id(),
            &budget_id,
            amount,
            &c.currency,
            &c.commitment_id,
            format!("release:{}:{}", c.commitment_id, inv.command_id),
            serde_json::json!({
                "commitment_id": c.commitment_id.to_string(),
                "command_id": inv.command_id.to_string(),
            }),
            &inv.command_id,
        )
        .await?;
    }
    c.committed_amount -= amount;
    c.lifecycle = if c.committed_amount.is_zero() {
        CommitmentLifecycle::Released
    } else {
        c.lifecycle
    };
    let updated = rows::update_commitment(tx, &c, spec.expected_version).await?;
    emit(
        tx,
        &updated,
        CommitmentEventKind::Released,
        serde_json::json!({
            "amount": crate::render::format_money(&amount),
        }),
        &inv.command_id,
    )
    .await?;
    Ok(updated)
}

/// `projects.commitment.cancel` — DRAFT/SUBMITTED → CANCELLED.
pub async fn cancel(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CommitmentTransitionSpec,
) -> Result<Commitment, ProjectsError> {
    let mut c = rows::get_commitment_for_update(tx, &ctx.entity_id(), &spec.commitment_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("commitment", spec.commitment_id))?;
    if c.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "commitment",
            spec.commitment_id,
        ));
    }
    if !matches!(
        c.lifecycle,
        CommitmentLifecycle::Draft | CommitmentLifecycle::Submitted
    ) {
        return Err(ProjectsError::forbidden(format!(
            "commitment_not_cancellable:{}",
            c.lifecycle.as_str()
        )));
    }
    c.lifecycle = CommitmentLifecycle::Cancelled;
    let updated = rows::update_commitment(tx, &c, spec.expected_version).await?;
    emit(
        tx,
        &updated,
        CommitmentEventKind::Cancelled,
        serde_json::json!({}),
        &inv.command_id,
    )
    .await?;
    Ok(updated)
}
