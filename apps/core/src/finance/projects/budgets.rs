//! The project budget authority — `proj_budgets` is the ONE place
//! project-spend headroom lives (handoff §13.4 + §25 acceptance:
//! "concurrent commitments cannot overspend hard budget"). Every
//! pipeline move flows through [`apply_transition`]: validate-then-write,
//! one `(from_stage → to_stage, amount)` journal event idempotent on a
//! semantic `dedupe_key`, and the materialized counters updated in the
//! same statement. A `HARD` budget refuses a draw that would take
//! `remaining` negative — the caller converts the typed
//! `INSUFFICIENT_RESIDUAL` into a recorded denial + parked WorkItem.
//!
//! Locking: `apply_transition` takes the budget row `FOR UPDATE` inside
//! the caller's tx, so concurrent draws on one budget serialize on the
//! row — the second transaction observes the first's committed counters.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

use super::digest;
use super::error::ProjectsError;
use super::rows;
use super::types::*;

/// The transition being journaled — kind + semantic dedupe + attribution.
pub struct Transition {
    pub kind: BudgetEventKind,
    /// `RELEASE` carries its `from_stage` explicitly; other kinds derive
    /// their pair from the kind.
    pub from_stage: Option<BudgetStage>,
    pub amount: Decimal,
    pub currency: String,
    /// Journal attribution — e.g. `("COMMITMENT", commitment_id)`.
    pub source_kind: &'static str,
    pub source_id: String,
    /// The semantic identity: two commands attempting the same logical
    /// transition converge on this key.
    pub dedupe_key: String,
    pub detail: serde_json::Value,
}

/// The result of one stage transition.
pub struct TransitionOutcome {
    /// `true` when an identical `dedupe_key` event already existed —
    /// the write converged (dedupe), counters untouched.
    pub deduplicated: bool,
    /// The journal row (existing or just-written).
    pub event: ProjectBudgetEvent,
    /// The budget row as it stands after the transition.
    pub budget: ProjectBudget,
}

/// Apply a stage transition to a project budget — the single primitive
/// through which every pipeline move flows.
///
/// `Err(INSUFFICIENT_RESIDUAL)` returns when a draw would breach the
/// limit under `HARD` enforcement or a `from_stage` lacks the headroom.
/// `Err(FORBIDDEN)` on currency/lifecycle mismatch (a `CLOSED` budget
/// accepts only `RELEASE` — open holds still drain).
pub async fn apply_transition(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    t: &Transition,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProjectsError> {
    let budget = rows::get_budget_for_update(tx, entity_id, budget_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("proj_budgets", budget_id))?;

    if budget.currency != t.currency {
        return Err(ProjectsError::forbidden(format!(
            "budget_currency_mismatch:{}",
            budget.currency
        )));
    }

    if t.amount <= Decimal::ZERO {
        return Err(ProjectsError::forbidden("transition_amount_nonpositive"));
    }

    // CLOSED budgets accept only RELEASE — existing holds drain.
    if budget.lifecycle == BudgetLifecycle::Closed && t.kind != BudgetEventKind::Release {
        return Err(ProjectsError::forbidden("budget_closed"));
    }

    // Converged write: the same semantic transition replays onto its
    // existing journal row — no second counter move.
    if let Some(existing) =
        rows::get_budget_event_by_dedupe(tx, entity_id, budget_id, &t.dedupe_key).await?
    {
        if existing.amount != t.amount {
            return Err(ProjectsError::idempotency_conflict(
                "proj_budget_events",
                &t.dedupe_key,
            ));
        }
        return Ok(TransitionOutcome {
            deduplicated: true,
            event: existing,
            budget,
        });
    }

    let (from_stage, to_stage) = (t.from_stage.or(t.kind.stages().0), t.kind.stages().1);

    // Stage headroom: a from_stage move cannot exceed what that stage
    // currently holds.
    if let Some(from) = from_stage {
        let held = match from {
            BudgetStage::Reserved => budget.reserved,
            BudgetStage::Committed => budget.committed,
            BudgetStage::Accrued => budget.accrued,
            BudgetStage::Invoiced => budget.invoiced,
            BudgetStage::Paid => budget.paid,
            BudgetStage::Released => {
                return Err(ProjectsError::forbidden("release_is_terminal"));
            }
        };
        if held < t.amount {
            return Err(ProjectsError::insufficient_residual(format!(
                "stage_headroom:{}:{}<{}",
                from.as_str(),
                crate::render::format_money(&held),
                crate::render::format_money(&t.amount),
            )));
        }
    }

    // Available-draw headroom: only RESERVE/COMMIT touch headroom.
    // HARD refuses; SOFT/ADVISORY proceed and show negative remaining.
    if from_stage.is_none() && to_stage != BudgetStage::Released {
        let remaining = budget.remaining();
        if remaining < t.amount && budget.enforcement == BudgetEnforcement::Hard {
            return Err(ProjectsError::insufficient_residual(format!(
                "budget_remaining:{}<{}",
                crate::render::format_money(&remaining),
                crate::render::format_money(&t.amount),
            )));
        }
    }

    let seq = budget.event_seq + 1;
    let event = ProjectBudgetEvent {
        event_id: digest::budget_event_identity(budget_id, &t.dedupe_key),
        entity_id: *entity_id,
        budget_id: *budget_id,
        seq,
        kind: t.kind,
        from_stage,
        to_stage,
        amount: t.amount,
        currency: budget.currency.clone(),
        source_kind: t.source_kind.to_string(),
        source_id: t.source_id.clone(),
        dedupe_key: t.dedupe_key.clone(),
        detail: Some(t.detail.clone()),
        command_id: *command_id,
        created_at: None,
    };
    let inserted = rows::insert_budget_event(
        tx,
        &event.event_id,
        entity_id,
        budget_id,
        seq,
        t.kind,
        from_stage,
        to_stage,
        &t.amount,
        &budget.currency,
        t.source_kind,
        &t.source_id,
        &t.dedupe_key,
        &t.detail,
        command_id,
    )
    .await?;
    if !inserted {
        // Lost a converged-insert race inside this tx — re-read.
        let existing = rows::get_budget_event_by_dedupe(tx, entity_id, budget_id, &t.dedupe_key)
            .await?
            .ok_or_else(|| ProjectsError::dependency("budget_event_converge"))?;
        if existing.amount != t.amount {
            return Err(ProjectsError::idempotency_conflict(
                "proj_budget_events",
                &t.dedupe_key,
            ));
        }
        return Ok(TransitionOutcome {
            deduplicated: true,
            event: existing,
            budget,
        });
    }

    let updated =
        rows::apply_budget_stage_move(tx, &budget, from_stage, to_stage, &t.amount).await?;
    Ok(TransitionOutcome {
        deduplicated: false,
        event,
        budget: updated,
    })
}

// ---------------------------------------------------------------------------
// Named transitions — the lane's vocabulary
// ---------------------------------------------------------------------------

/// `available → COMMITTED` — a commitment approval's draw. This is the
/// transition the barrier test races.
pub async fn commit(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    commitment_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProjectsError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Commit,
            from_stage: None,
            amount,
            currency: currency.to_string(),
            source_kind: "COMMITMENT",
            source_id: commitment_id.to_string(),
            dedupe_key: format!("commit:{commitment_id}"),
            detail: serde_json::json!({
                "commitment_id": commitment_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

/// `COMMITTED → ACCRUED` — a commitment consumption accrues the spend.
pub async fn accrue(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    commitment_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProjectsError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Accrue,
            from_stage: Some(BudgetStage::Committed),
            amount,
            currency: currency.to_string(),
            source_kind: "COMMITMENT",
            source_id: commitment_id.to_string(),
            dedupe_key: format!("accrue:{commitment_id}:{command_id}"),
            detail: serde_json::json!({
                "commitment_id": commitment_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

/// `ACCRUED → COMMITTED` — a consumption reversal returns the value.
pub async fn unaccrue(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    commitment_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProjectsError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Unaccrue,
            from_stage: Some(BudgetStage::Accrued),
            amount,
            currency: currency.to_string(),
            source_kind: "COMMITMENT",
            source_id: commitment_id.to_string(),
            dedupe_key: format!("unaccrue:{commitment_id}:{command_id}"),
            detail: serde_json::json!({
                "commitment_id": commitment_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

/// `COMMITTED → RELEASED` — release a hold back to headroom. The dedupe
/// key is supplied (command-scoped for partial releases).
#[allow(clippy::too_many_arguments)]
pub async fn release(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    commitment_id: &Uuid,
    dedupe_key: String,
    detail: serde_json::Value,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProjectsError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Release,
            from_stage: Some(BudgetStage::Committed),
            amount,
            currency: currency.to_string(),
            source_kind: "COMMITMENT",
            source_id: commitment_id.to_string(),
            dedupe_key,
            detail,
        },
        command_id,
    )
    .await
}

/// `ACCRUED → INVOICED` — the bill-side hook (`budget.mark_invoiced`).
pub async fn invoice(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    invoice_ref: &str,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProjectsError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Invoice,
            from_stage: Some(BudgetStage::Accrued),
            amount,
            currency: currency.to_string(),
            source_kind: "INVOICE_REF",
            source_id: invoice_ref.to_string(),
            dedupe_key: format!("invoice:{invoice_ref}:{budget_id}"),
            detail: serde_json::json!({
                "invoice_ref": invoice_ref,
                "budget_id": budget_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

/// `INVOICED → PAID` — the settlement-side hook (`budget.mark_paid`).
pub async fn pay(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    settlement_ref: &str,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProjectsError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Pay,
            from_stage: Some(BudgetStage::Invoiced),
            amount,
            currency: currency.to_string(),
            source_kind: "SETTLEMENT_REF",
            source_id: settlement_ref.to_string(),
            dedupe_key: format!("pay:{settlement_ref}:{budget_id}"),
            detail: serde_json::json!({
                "settlement_ref": settlement_ref,
                "budget_id": budget_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

// ---------------------------------------------------------------------------
// Domain entry points — budget admin commands
// ---------------------------------------------------------------------------

/// `projects.budget.create` — open a new ACTIVE project budget.
pub async fn create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &BudgetCreateSpec,
) -> Result<ProjectBudget, ProjectsError> {
    let project = rows::get_project(tx, &ctx.entity_id(), &spec.project_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("project", spec.project_id))?;
    if project.lifecycle.is_terminal() {
        return Err(ProjectsError::forbidden(format!(
            "project_terminal:{}",
            project.lifecycle.as_str()
        )));
    }
    let enforcement = BudgetEnforcement::parse(&spec.enforcement)
        .ok_or_else(|| ProjectsError::forbidden("enforcement_invalid"))?;
    crate::finance::context::CurrencyCode::parse(&spec.currency).map_err(ProjectsError::from)?;
    if spec.currency != project.currency {
        return Err(ProjectsError::forbidden(format!(
            "budget_currency_mismatch:{}",
            project.currency
        )));
    }
    if spec.name.trim().is_empty() || spec.name.len() > 127 {
        return Err(ProjectsError::forbidden("budget_name_invalid"));
    }
    if spec.limit_amount < Decimal::ZERO {
        return Err(ProjectsError::forbidden("limit_negative"));
    }
    if spec.period_end.naive() <= spec.period_start.naive() {
        return Err(ProjectsError::forbidden("period_inverted"));
    }
    let budget = ProjectBudget {
        budget_id: digest::budget_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        project_id: spec.project_id,
        name: spec.name.trim().to_string(),
        currency: spec.currency.clone(),
        enforcement,
        period_start: spec.period_start,
        period_end: spec.period_end,
        limit_amount: spec.limit_amount,
        reserved: Decimal::ZERO,
        committed: Decimal::ZERO,
        accrued: Decimal::ZERO,
        invoiced: Decimal::ZERO,
        paid: Decimal::ZERO,
        released: Decimal::ZERO,
        lifecycle: BudgetLifecycle::Active,
        event_seq: 0,
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    rows::insert_budget(tx, &budget).await
}

/// `projects.budget.close` — freeze the budget: nothing new draws, open
/// holds can still `RELEASE` back.
pub async fn close(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    spec: &BudgetTransitionSpec,
) -> Result<ProjectBudget, ProjectsError> {
    let budget = rows::get_budget_for_update(tx, &ctx.entity_id(), &spec.budget_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("proj_budgets", spec.budget_id))?;
    if budget.lifecycle == BudgetLifecycle::Closed {
        return Err(ProjectsError::forbidden("budget_already_closed"));
    }
    rows::close_budget(tx, &budget, spec.expected_version).await
}
