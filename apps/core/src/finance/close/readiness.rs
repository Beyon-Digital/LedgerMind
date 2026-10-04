//! Deterministic readiness — append-only snapshots + per-check results.
//!
//! §14.7: readiness is a deterministic SET of results with
//! timestamps/source versions — never a percentage. Two rules do the
//! heavy lifting:
//!   * at evaluation every check records a data-derived `source_version`
//!     token alongside its verdict;
//!   * at read/commit, recomputing a stored check's token yields the
//!     effective verdict: stored `PASS`/`WAIVED` + moved token = STALE —
//!     flagged, never green.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use super::checks::{self, CheckScope};
use super::error::CloseError;
use super::rows;
use super::types::*;

/// Evaluate every check live — no writes (the gate may still rewrite
/// verdicts under the exception policy before persisting).
pub async fn evaluate_all(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    checks: &[DefinitionCheck],
) -> Result<Vec<CheckOutcome>, CloseError> {
    let mut outcomes = Vec::with_capacity(checks.len());
    for check in checks {
        outcomes.push(checks::evaluate(tx, scope, check).await?);
    }
    Ok(outcomes)
}

/// Persist a readiness snapshot + its per-check results inside the
/// caller's transaction. `for_commit` marks the snapshot written inside
/// the commit gate (never signoff-attestable).
#[allow(clippy::too_many_arguments)]
pub async fn write_snapshot(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    run: &CloseRun,
    outcomes: &[CheckOutcome],
    for_commit: bool,
    evaluator: &(String, Uuid),
    command_id: &Uuid,
) -> Result<Uuid, CloseError> {
    let snapshot_id = rows::snapshot_id(&run.run_id, command_id);
    rows::insert_snapshot(
        tx,
        &snapshot_id,
        &run.run_id,
        run.definition_version,
        scope.book_head,
        for_commit,
        &evaluator.0,
        &evaluator.1,
        command_id,
    )
    .await?;
    for outcome in outcomes {
        rows::insert_result(tx, &snapshot_id, outcome).await?;
    }
    Ok(snapshot_id)
}

/// Evaluate + persist in one step (the `readiness.evaluate` path).
pub async fn evaluate_into_snapshot(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    run: &CloseRun,
    checks: &[DefinitionCheck],
    evaluator: &(String, Uuid),
    command_id: &Uuid,
) -> Result<(Uuid, Vec<CheckOutcome>), CloseError> {
    let outcomes = evaluate_all(tx, scope, checks).await?;
    let snapshot_id =
        write_snapshot(tx, scope, run, &outcomes, false, evaluator, command_id).await?;
    Ok((snapshot_id, outcomes))
}

/// A stored result plus its derived effective verdict.
#[derive(Debug, Clone)]
pub struct EffectiveResult {
    /// The stored row.
    pub result: ReadinessResult,
    /// The verdict the row is worth now (`Stale` when the source moved).
    pub effective: Verdict,
    /// The recomputed live token.
    pub live_source_version: serde_json::Value,
}

/// Read a snapshot's results and derive effective verdicts by
/// recomputing each check's source token live. The version's check set
/// (`checks`) supplies the params the signature needs. A stored
/// PASS/WAIVED row keeps its level/kind but a moved token still flags
/// STALE.
pub async fn effective_results(
    tx: &DatabaseTransaction,
    scope: &CheckScope,
    snapshot_id: &Uuid,
    checks: &[DefinitionCheck],
) -> Result<Vec<EffectiveResult>, CloseError> {
    let stored = rows::results_for_snapshot(tx, snapshot_id).await?;
    let mut out = Vec::with_capacity(stored.len());
    for result in stored {
        let check = checks
            .iter()
            .find(|c| c.check_key == result.check_key)
            .cloned()
            .unwrap_or(DefinitionCheck {
                check_key: result.check_key.clone(),
                ordinal: 0,
                kind: result.kind,
                level: result.level,
                params: serde_json::json!({}),
                evidence_required: false,
                waivable: false,
            });
        let live = checks::source_signature(tx, scope, &check).await?;
        let effective = if result.verdict.is_green() && live != result.source_version {
            Verdict::Stale
        } else {
            result.verdict
        };
        out.push(EffectiveResult {
            result,
            effective,
            live_source_version: live,
        });
    }
    Ok(out)
}

/// Whether the stored snapshot's verdict set equals the live outcome
/// set — the signoff-carry rule. Signoffs attest a recorded verdict
/// set; they carry into a commit only when the live evaluation under
/// the period locks produces byte-identical (verdict, source_version)
/// per check. Any drift requires re-attestation.
pub fn verdict_sets_equal(stored: &[ReadinessResult], live: &[CheckOutcome]) -> bool {
    if stored.len() != live.len() {
        return false;
    }
    live.iter().all(|o| {
        stored.iter().any(|s| {
            s.check_key == o.check_key
                && s.verdict == o.verdict
                && s.source_version == o.source_version
        })
    })
}

/// The attestation comparison against stored results — for the commit
/// gate: returns the snapshot whose (verdict, source_version) set
/// matches live, if one exists.
pub fn matching_verdict_set<'a>(
    candidates: &'a [(Uuid, Vec<ReadinessResult>)],
    live: &[CheckOutcome],
) -> Option<&'a Uuid> {
    candidates
        .iter()
        .find(|(_, results)| verdict_sets_equal(results, live))
        .map(|(id, _)| id)
}
