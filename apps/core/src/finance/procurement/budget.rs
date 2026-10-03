//! The budget authority — `proc_budgets` is the ONE place spend
//! headroom lives (§13.2 "single budget authority"; no parallel
//! reservation model exists anywhere in this lane). Every pipeline
//! move flows through [`apply_transition`]: validate-then-write, one
//! `(from_stage → to_stage, amount)` journal event idempotent on a
//! semantic `dedupe_key`, and the materialized counters updated in the
//! same statement. A `HARD` budget refuses a draw that would take
//! `remaining` negative — the caller converts the typed
//! `INSUFFICIENT_RESIDUAL` into a recorded denial + parked WorkItem.
//!
//! Locking: the caller must already hold the domain aggregate's row
//! lock (requisition/PO `FOR UPDATE`); `apply_transition` takes the
//! budget row `FOR UPDATE` itself, so concurrent draws on one budget
//! serialize on the row — the second transaction observes the first's
//! committed counters.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

use super::digest;
use super::error::ProcurementError;
use super::rows;
use super::types::*;

/// The transition being journaled — kind + semantic dedupe + attribution.
pub struct Transition {
    pub kind: BudgetEventKind,
    /// `RELEASE` carries its `from_stage` explicitly (RESERVED or
    /// COMMITTED); other kinds derive their pair from the kind.
    pub from_stage: Option<BudgetStage>,
    pub amount: Decimal,
    pub currency: String,
    /// Journal attribution — e.g. `("PO_LINE", po_line_id)`.
    pub source_kind: &'static str,
    pub source_id: String,
    /// The semantic identity: two commands attempting the same logical
    /// transition converge on this key. Per-command transitions (a
    /// partial cancel release) embed the command id; semantic one-shots
    /// (a requisition's reservation) embed the aggregate id.
    pub dedupe_key: String,
    pub detail: serde_json::Value,
}

/// The result of one stage transition.
pub struct TransitionOutcome {
    /// `true` when an identical `dedupe_key` event already existed —
    /// the write converged (dedupe), counters untouched.
    pub deduplicated: bool,
    /// The journal row (existing or just-written).
    pub event: BudgetEvent,
    /// The budget row as it stands after the transition.
    pub budget: Budget,
}

/// Apply a stage transition to a budget — the single primitive through
/// which every pipeline move flows.
///
/// `Err(INSUFFICIENT_RESIDUAL)` returns when a draw would breach the
/// limit under `HARD` enforcement or a `from_stage` lacks the headroom.
/// `Err(FORBIDDEN)` on currency/lifecycle mismatch (a `CLOSED` budget
/// accepts only `RELEASE` — open holds still drain).
///
/// The budget row is taken `FOR UPDATE` inside the caller's tx; the
/// returned [`TransitionOutcome`] carries the post-move row.
pub async fn apply_transition(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    t: &Transition,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProcurementError> {
    let budget = rows::get_budget_for_update(tx, entity_id, budget_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_budgets", budget_id))?;

    if budget.currency != t.currency {
        return Err(ProcurementError::forbidden(format!(
            "budget_currency_mismatch:{}",
            budget.currency
        )));
    }

    if t.amount <= Decimal::ZERO {
        return Err(ProcurementError::forbidden("transition_amount_nonpositive"));
    }

    // CLOSED budgets accept only RELEASE — existing holds drain.
    if budget.lifecycle == BudgetLifecycle::Closed && t.kind != BudgetEventKind::Release {
        return Err(ProcurementError::forbidden("budget_closed"));
    }

    // Converged write: the same semantic transition replays onto its
    // existing journal row — no second counter move.
    if let Some(existing) =
        rows::get_budget_event_by_dedupe(tx, entity_id, budget_id, &t.dedupe_key).await?
    {
        if existing.amount != t.amount {
            return Err(ProcurementError::idempotency_conflict(
                "proc_budget_events",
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
    // currently holds (accrued can't unaccrue more than it holds, etc.).
    if let Some(from) = from_stage {
        let held = match from {
            BudgetStage::Reserved => budget.reserved,
            BudgetStage::Committed => budget.committed,
            BudgetStage::Accrued => budget.accrued,
            BudgetStage::Invoiced => budget.invoiced,
            BudgetStage::Paid => budget.paid,
            BudgetStage::Released => {
                return Err(ProcurementError::forbidden("release_is_terminal"));
            }
        };
        if held < t.amount {
            return Err(ProcurementError::insufficient_residual(format!(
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
            return Err(ProcurementError::insufficient_residual(format!(
                "budget_remaining:{}<{}",
                crate::render::format_money(&remaining),
                crate::render::format_money(&t.amount),
            )));
        }
    }

    let seq = budget.event_seq + 1;
    let event = BudgetEvent {
        event_id: digest::budget_event_identity(budget_id, &t.dedupe_key),
        entity_id: *entity_id,
        budget_id: *budget_id,
        seq,
        kind: t.kind,
        from_stage: from_stage.map(|s| s.as_str().to_string()),
        to_stage: to_stage.as_str().to_string(),
        amount: t.amount,
        currency: budget.currency.clone(),
        source_kind: t.source_kind.to_string(),
        source_id: t.source_id.clone(),
        dedupe_key: t.dedupe_key.clone(),
        detail: Some(t.detail.clone()),
        command_id: *command_id,
        created_at: None,
    };
    let inserted = rows::insert_budget_event(tx, &event).await?;
    let Some(event_row) = inserted else {
        // Lost a converged-insert race inside this tx — re-read.
        let existing = rows::get_budget_event_by_dedupe(tx, entity_id, budget_id, &t.dedupe_key)
            .await?
            .ok_or_else(|| ProcurementError::dependency("budget_event_converge"))?;
        if existing.amount != t.amount {
            return Err(ProcurementError::idempotency_conflict(
                "proc_budget_events",
                &t.dedupe_key,
            ));
        }
        return Ok(TransitionOutcome {
            deduplicated: true,
            event: existing,
            budget,
        });
    };

    let updated = match from_stage {
        Some(from) => {
            rows::apply_budget_stage_move(tx, &budget, Some(from), to_stage, &t.amount).await?
        }
        None => rows::apply_budget_stage_move(tx, &budget, None, to_stage, &t.amount).await?,
    };
    Ok(TransitionOutcome {
        deduplicated: false,
        event: event_row,
        budget: updated,
    })
}

// ---------------------------------------------------------------------------
// Named transitions — the lane's full vocabulary
// ---------------------------------------------------------------------------

/// `available → RESERVED` — a requisition approval's hold.
pub async fn reserve(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    requisition_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProcurementError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Reserve,
            from_stage: None,
            amount,
            currency: currency.to_string(),
            source_kind: "REQUISITION",
            source_id: requisition_id.to_string(),
            dedupe_key: format!("reserve:req:{requisition_id}"),
            detail: serde_json::json!({
                "requisition_id": requisition_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

/// `available → COMMITTED` — a standalone PO approval's commitment.
pub async fn commit(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    po_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProcurementError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Commit,
            from_stage: None,
            amount,
            currency: currency.to_string(),
            source_kind: "PURCHASE_ORDER",
            source_id: po_id.to_string(),
            dedupe_key: format!("commit:po:{po_id}"),
            detail: serde_json::json!({
                "po_id": po_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

/// `AVAILABLE → COMMITTED` — a tolerance-approved over-receipt draws
/// the never-committed excess (received value above the PO's ordered
/// total) into COMMITTED so the accrue that follows can move the full
/// received value. Hard-limit shortfall denies exactly like `commit`.
pub async fn commit_over_receipt(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    receipt_line_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProcurementError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Commit,
            from_stage: None,
            amount,
            currency: currency.to_string(),
            source_kind: "RECEIPT_LINE",
            source_id: receipt_line_id.to_string(),
            dedupe_key: format!("commit:receipt-line:{receipt_line_id}"),
            detail: serde_json::json!({
                "receipt_line_id": receipt_line_id.to_string(),
                "cause": "over_receipt_excess",
            }),
        },
        command_id,
    )
    .await
}

/// `RESERVED|COMMITTED → RELEASED` — release a hold back to headroom.
/// `from_stage` names which bucket drains; the dedupe key is supplied
/// (semantic for one-shot releases, command-scoped for partial cancels).
#[allow(clippy::too_many_arguments)]
pub async fn release(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    from_stage: BudgetStage,
    amount: Decimal,
    currency: &str,
    source: (&'static str, String),
    dedupe_key: String,
    detail: serde_json::Value,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProcurementError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Release,
            from_stage: Some(from_stage),
            amount,
            currency: currency.to_string(),
            source_kind: source.0,
            source_id: source.1,
            dedupe_key,
            detail,
        },
        command_id,
    )
    .await
}

/// `COMMITTED → ACCRUED` — a posted receipt line's value accrues.
pub async fn accrue(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    receipt_line_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProcurementError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Accrue,
            from_stage: Some(BudgetStage::Committed),
            amount,
            currency: currency.to_string(),
            source_kind: "RECEIPT_LINE",
            source_id: receipt_line_id.to_string(),
            dedupe_key: format!("accrue:receipt-line:{receipt_line_id}"),
            detail: serde_json::json!({
                "receipt_line_id": receipt_line_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

/// `ACCRUED → COMMITTED` — a posted return moves un-billed value back
/// to outstanding.
pub async fn unaccrue(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    receipt_line_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProcurementError> {
    apply_transition(
        tx,
        entity_id,
        budget_id,
        &Transition {
            kind: BudgetEventKind::Unaccrue,
            from_stage: Some(BudgetStage::Accrued),
            amount,
            currency: currency.to_string(),
            source_kind: "RECEIPT_LINE",
            source_id: receipt_line_id.to_string(),
            dedupe_key: format!("unaccrue:receipt-line:{receipt_line_id}"),
            detail: serde_json::json!({
                "receipt_line_id": receipt_line_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

/// `ACCRUED → INVOICED` — the O04 bill-side hook (`mark_billed`).
#[allow(clippy::too_many_arguments)]
pub async fn invoice(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    invoice_ref: &str,
    po_line_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProcurementError> {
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
            dedupe_key: format!("invoice:{invoice_ref}:{po_line_id}"),
            detail: serde_json::json!({
                "invoice_ref": invoice_ref,
                "po_line_id": po_line_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

/// `INVOICED → PAID` — the C05 settlement-side hook (`mark_paid`).
#[allow(clippy::too_many_arguments)]
pub async fn pay(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    budget_id: &Uuid,
    amount: Decimal,
    currency: &str,
    settlement_ref: &str,
    po_line_id: &Uuid,
    command_id: &Uuid,
) -> Result<TransitionOutcome, ProcurementError> {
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
            dedupe_key: format!("pay:{settlement_ref}:{po_line_id}"),
            detail: serde_json::json!({
                "settlement_ref": settlement_ref,
                "po_line_id": po_line_id.to_string(),
            }),
        },
        command_id,
    )
    .await
}

// ---------------------------------------------------------------------------
// Domain entry points — budget admin commands
// ---------------------------------------------------------------------------

/// `procurement.budget.create` — open a new ACTIVE budget.
pub async fn create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &BudgetCreateSpec,
) -> Result<Budget, ProcurementError> {
    let enforcement = BudgetEnforcement::parse(&spec.enforcement)
        .ok_or_else(|| ProcurementError::forbidden("enforcement_invalid"))?;
    crate::finance::context::CurrencyCode::parse(&spec.currency).map_err(ProcurementError::from)?;
    if spec.name.trim().is_empty() || spec.name.len() > 127 {
        return Err(ProcurementError::forbidden("budget_name_invalid"));
    }
    if spec.limit_amount < Decimal::ZERO {
        return Err(ProcurementError::forbidden("limit_negative"));
    }
    if spec.period_end.naive() <= spec.period_start.naive() {
        return Err(ProcurementError::forbidden("period_inverted"));
    }
    let budget = Budget {
        budget_id: digest::budget_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        book_id: spec.book_id.or_else(|| ctx.book_id()),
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

/// `procurement.budget.close` — freeze the budget: nothing new draws,
/// open holds can still `RELEASE` back.
pub async fn close(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    spec: &BudgetCloseSpec,
) -> Result<Budget, ProcurementError> {
    let budget = rows::get_budget_for_update(tx, &ctx.entity_id(), &spec.budget_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_budgets", spec.budget_id))?;
    if budget.lifecycle == BudgetLifecycle::Closed {
        return Err(ProcurementError::forbidden("budget_already_closed"));
    }
    rows::close_budget_row(tx, &budget).await
}
