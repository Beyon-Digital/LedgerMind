//! The commit gate (§5.4, §14.7) — the piece that makes close NOT a
//! checkbox:
//!
//!   1. The period row is taken `FOR UPDATE` (postings hold `FOR SHARE`
//!      on the same row — the race serializes), then the calendar guard,
//!      matching the kernel's own transition lock order.
//!   2. Every check in the run's pinned definition version is
//!      re-evaluated LIVE under those locks — a cached snapshot can
//!      never bypass a blocker that appeared after it was stored.
//!   3. HARD checks must be PASS — FAIL or UNAVAILABLE deny the commit.
//!   4. SOFT FAIL/UNAVAILABLE deny unless the check is waivable, the
//!      definition's exception policy allows waivers, and the command
//!      carries a waiver note — recorded as verdict WAIVED.
//!   5. Evidence + signoff gates: required evidence must be bound;
//!      signoffs carry only when they attest a stored verdict set
//!      byte-identical to the live evaluation (verdict + source token).
//!   6. Only then does `context::transition_period` flip the state and
//!      the epoch watermark advance.

use sea_orm::DatabaseTransaction;
use serde_json::json;
use uuid::Uuid;

use crate::finance::context::{self, FiscalPeriod, PeriodState};

use super::checks::{self, CheckScope};
use super::error::CloseError;
use super::readiness;
use super::rows;
use super::types::*;

/// The close stage being committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitStage {
    /// OPEN -> SOFT_CLOSED (soft stage; the run stays OPEN).
    Soft,
    /// SOFT_CLOSED -> CLOSED (final; the run commits).
    Full,
}

impl CommitStage {
    /// Wire token.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Soft => "SOFT_CLOSED",
            Self::Full => "CLOSED",
        }
    }

    /// Parse the payload token.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "SOFT_CLOSED" => Some(Self::Soft),
            "CLOSED" => Some(Self::Full),
            _ => None,
        }
    }

    /// The period state this stage lands on.
    pub fn target_state(&self) -> PeriodState {
        match self {
            Self::Soft => PeriodState::SoftClosed,
            Self::Full => PeriodState::Closed,
        }
    }
}

/// The gate's outcome — a fully populated decision record.
#[derive(Debug)]
pub struct GateDecision {
    /// Whether every gate passed.
    pub allowed: bool,
    /// Denial reason token when `!allowed`.
    pub deny_reason: Option<String>,
    /// The live evaluation results (as stored on the commit snapshot —
    /// waivers already applied).
    pub outcomes: Vec<CheckOutcome>,
    /// The commit snapshot id.
    pub snapshot_id: Uuid,
    /// The transitioned period (when allowed).
    pub period: Option<FiscalPeriod>,
    /// Check keys the policy waived at this commit.
    pub waived: Vec<String>,
    /// Distinct principals whose signoffs carried.
    pub signoffs_carried: i64,
}

/// Run the gate. `expected_version` is the run's row_version assert;
/// `waiver_note` arms the exception policy for SOFT checks.
#[allow(clippy::too_many_arguments)]
pub async fn commit_gate(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    command_id: &Uuid,
    evaluator: &(String, Uuid),
    run: &CloseRun,
    stage: CommitStage,
    expected_version: i64,
    waiver_note: Option<&str>,
) -> Result<GateDecision, CloseError> {
    // --- the close-side lock protocol -----------------------------------
    // Period row FOR UPDATE first: a racing posting's FOR SHARE
    // (`period_guard_for`) serializes behind us — it lands in-period or
    // rejects, never both. Calendar guard next (kernel order).
    if rows::lock_period_row(tx, &run.fiscal_period_id).await?.is_none() {
        return Err(CloseError::not_found("fiscal_periods", run.fiscal_period_id));
    }
    context::lock_calendar_guard(tx, book_id).await?;

    let period = context::get_fiscal_period(tx, run.fiscal_period_id)
        .await?
        .ok_or_else(|| CloseError::not_found("fiscal_periods", run.fiscal_period_id))?;
    if period.book_id != book_id {
        return Err(CloseError::forbidden("period_scope"));
    }
    let _ = entity_id;

    // Expected predecessor under the lock.
    let expected_pred = match stage {
        CommitStage::Soft => PeriodState::Open,
        CommitStage::Full => PeriodState::SoftClosed,
    };
    if period.state != expected_pred {
        return Err(CloseError::forbidden(format!(
            "period_state:{}",
            period.state.as_str()
        )));
    }
    if run.row_version != expected_version {
        return Err(CloseError::version_conflict("close_runs", run.run_id));
    }

    // --- live re-evaluation under the locks ------------------------------
    let checks = rows::list_checks(tx, &run.definition_id, run.definition_version).await?;
    if checks.is_empty() {
        return Err(CloseError::dependency("definition_checks_missing"));
    }
    let definition = rows::get_definition(tx, &run.definition_id)
        .await?
        .ok_or_else(|| CloseError::dependency("definition_missing"))?;
    let scope = CheckScope {
        entity_id,
        book_id,
        period: period.clone(),
        book_head: rows::book_head(tx, &book_id).await?,
    };
    let mut outcomes = Vec::with_capacity(checks.len());
    for check in &checks {
        outcomes.push(checks::evaluate(tx, &scope, check).await?);
    }

    // --- hard gate -------------------------------------------------------
    for (check, outcome) in checks.iter().zip(outcomes.iter()) {
        if check.level == CheckLevel::Hard && outcome.verdict != Verdict::Pass {
            let snapshot_id = write_gate_snapshot(
                tx,
                &scope,
                run,
                &outcomes,
                evaluator,
                command_id,
            )
            .await?;
            return Ok(GateDecision {
                allowed: false,
                deny_reason: Some(format!("hard_blocker:{}", check.check_key)),
                outcomes,
                snapshot_id,
                period: None,
                waived: vec![],
                signoffs_carried: 0,
            });
        }
    }

    // --- exception policy for SOFT failures ------------------------------
    let policy_allows_waiver = definition
        .exception_policy
        .get("waive_soft")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let note_ok = waiver_note
        .map(|n| !n.trim().is_empty() && n.len() <= 512)
        .unwrap_or(false);
    let mut waived = Vec::new();
    for (check, outcome) in checks.iter().zip(outcomes.iter_mut()) {
        if check.level == CheckLevel::Soft && !outcome.verdict.is_green() {
            if check.waivable && policy_allows_waiver && note_ok {
                outcome.verdict = Verdict::Waived;
                waived.push(check.check_key.clone());
            } else {
                let snapshot_id = write_gate_snapshot(
                    tx,
                    &scope,
                    run,
                    &outcomes,
                    evaluator,
                    command_id,
                )
                .await?;
                return Ok(GateDecision {
                    allowed: false,
                    deny_reason: Some(format!("soft_blocker:{}", check.check_key)),
                    outcomes,
                    snapshot_id,
                    period: None,
                    waived,
                    signoffs_carried: 0,
                });
            }
        }
    }

    // --- evidence gate ---------------------------------------------------
    let bound = rows::evidence_for_run(tx, &run.run_id).await?;
    for check in &checks {
        if check.evidence_required {
            let covered = bound.iter().any(|(_, k)| {
                k.as_deref() == Some(check.check_key.as_str()) || k.is_none()
            });
            if !covered {
                let snapshot_id = write_gate_snapshot(
                    tx,
                    &scope,
                    run,
                    &outcomes,
                    evaluator,
                    command_id,
                )
                .await?;
                return Ok(GateDecision {
                    allowed: false,
                    deny_reason: Some(format!("evidence_missing:{}", check.check_key)),
                    outcomes,
                    snapshot_id,
                    period: None,
                    waived,
                    signoffs_carried: 0,
                });
            }
        }
    }

    // --- signoff gate ----------------------------------------------------
    let mut signoffs_carried = 0i64;
    if definition.required_signoffs > 0 {
        // Signoffs carry iff they attest a stored snapshot whose
        // (verdict, source_version) set equals the live one — a cached
        // attestation can never ride on moved data.
        let snapshots = rows::snapshots_for_run(tx, &run.run_id).await?;
        let mut candidates = Vec::new();
        let mut signoffs_by_snapshot = std::collections::HashMap::new();
        for snap in &snapshots {
            if snap.for_commit {
                continue;
            }
            let results = rows::results_for_snapshot(tx, &snap.snapshot_id).await?;
            signoffs_by_snapshot.insert(
                snap.snapshot_id,
                rows::signoffs_for_snapshot(tx, &snap.snapshot_id).await?,
            );
            candidates.push((snap.snapshot_id, results));
        }
        let attested = readiness::matching_verdict_set(&candidates, &outcomes);
        let principals = attested
            .and_then(|sid| signoffs_by_snapshot.get(sid))
            .map(|signoffs| {
                signoffs
                    .iter()
                    .map(|(_, _, pid)| pid.clone())
                    .collect::<std::collections::HashSet<_>>()
            })
            .unwrap_or_default();
        let any_signoffs = signoffs_by_snapshot.values().any(|s| !s.is_empty());
        signoffs_carried = principals.len() as i64;
        if signoffs_carried < definition.required_signoffs as i64 {
            let snapshot_id = write_gate_snapshot(
                tx,
                &scope,
                run,
                &outcomes,
                evaluator,
                command_id,
            )
            .await?;
            // Zero attestations anywhere = missing; attestations that
            // exist but on no matching snapshot = stale.
            let reason = if any_signoffs {
                "signoffs_stale".to_string()
            } else {
                "signoffs_missing".to_string()
            };
            return Ok(GateDecision {
                allowed: false,
                deny_reason: Some(reason),
                outcomes,
                snapshot_id,
                period: None,
                waived,
                signoffs_carried,
            });
        }
    }

    // --- commit ----------------------------------------------------------
    let snapshot_id = write_gate_snapshot(tx, &scope, run, &outcomes, evaluator, command_id).await?;
    let transitioned = context::transition_period(
        tx,
        period.id,
        stage.target_state(),
        Some(*command_id),
        period.version,
    )
    .await?;
    let full = stage == CommitStage::Full;
    let stamped = rows::mark_run_committed(
        tx,
        &run.run_id,
        run.row_version,
        &snapshot_id,
        command_id,
        full,
    )
    .await?;
    if !stamped {
        return Err(CloseError::version_conflict("close_runs", run.run_id));
    }
    if full {
        rows::bump_close_epoch(tx, &book_id, &period.id, command_id).await?;
    }
    Ok(GateDecision {
        allowed: true,
        deny_reason: None,
        outcomes,
        snapshot_id,
        period: Some(transitioned),
        waived,
        signoffs_carried,
    })
}

/// Persist the commit-gate snapshot + outcomes (for_commit = true —
/// the gate's own attestation, never signoff-attestable).
async fn write_gate_snapshot(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    run: &CloseRun,
    outcomes: &[CheckOutcome],
    evaluator: &(String, Uuid),
    command_id: &Uuid,
) -> Result<Uuid, CloseError> {
    readiness::write_snapshot(tx, scope, run, outcomes, true, evaluator, command_id).await
}

/// Render outcomes as the command result JSON.
pub fn outcomes_json(outcomes: &[CheckOutcome]) -> serde_json::Value {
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
