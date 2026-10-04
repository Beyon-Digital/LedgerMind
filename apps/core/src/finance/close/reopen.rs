//! Reopen (§5.4 + §14.7) — CLOSED -> OPEN under a bound P10 approval
//! through `context::reopen_period`. A reopen NEVER mutates history:
//! the dependent-surface invalidation is itself an append-only ledger
//! (close_invalidations) and the (book, period) reopen epoch bumps so
//! any snapshot/report built under an older epoch is stale by
//! definition. `temporal_snapshot_manifests` is append-only — we record
//! the invalidation, we do not touch the manifest.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::json;
use uuid::Uuid;

use crate::finance::context::{self, FiscalPeriod};
use crate::finance::workflow::approval;

use super::error::CloseError;
use super::rowutil as ru;
use super::rows;
use super::types::*;

/// The invalidation subjects a reopen records.
#[derive(Debug)]
pub struct ReopenOutcome {
    /// The reopened period.
    pub period: FiscalPeriod,
    /// Invalidation rows written ((subject_kind, subject_id)).
    pub invalidations: Vec<(String, String)>,
    /// The reopened run (when one was stamped).
    pub run_id: Option<Uuid>,
    /// The new reopen epoch.
    pub reopen_epoch: i64,
}

/// Reopen `period_id` inside the caller's transaction.
///
/// Caller contract: the bound approval was already `verify_binding`-ed
/// against the would-be envelope digest; this function consumes it LAST
/// — after every gate passed — via `consume_binding` in the service.
pub async fn reopen(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
    period_id: &Uuid,
    command_id: &Uuid,
    reason: &str,
    expected_version: i32,
) -> Result<ReopenOutcome, CloseError> {
    if reason.trim().is_empty() || reason.len() > 512 {
        return Err(CloseError::forbidden("reason_bound"));
    }

    // The kernel's own reopen drives the state transition — period FOR
    // UPDATE + calendar guard + CLOSED-only validation + LOCKED denial
    // all live there. Our job is the invalidation bookkeeping around it.
    let transitioned = context::reopen_period(tx, *period_id, *command_id, reason, expected_version)
        .await
        .map_err(CloseError::from)?;
    if transitioned.book_id != book_id {
        return Err(CloseError::forbidden("period_scope"));
    }

    let mut invalidations: Vec<(String, String)> = Vec::new();

    // 1) Every readiness snapshot of every run covering this period is
    //    invalidated — it attests a closed world that no longer holds.
    let mut runs = Vec::new();
    if let Some(open) = rows::open_run_for_period(tx, &book_id, period_id).await? {
        runs.push(open);
    }
    if let Some(latest) = rows::latest_run_for_period(tx, &book_id, period_id).await? {
        if !runs.iter().any(|r| r.run_id == latest.run_id) {
            runs.push(latest);
        }
    }
    for run in &runs {
        let snapshots = rows::snapshots_for_run(tx, &run.run_id).await?;
        for snap in &snapshots {
            let iid = rows::invalidation_id(
                command_id,
                InvalidationKind::ReadinessSnapshot.as_str(),
                &snap.snapshot_id.to_string(),
            );
            rows::insert_invalidation(
                tx,
                &iid,
                &entity_id,
                &book_id,
                period_id,
                InvalidationKind::ReadinessSnapshot.as_str(),
                &snap.snapshot_id.to_string(),
                command_id,
                Some(reason),
            )
            .await?;
            invalidations.push((
                InvalidationKind::ReadinessSnapshot.as_str().to_string(),
                snap.snapshot_id.to_string(),
            ));
        }
    }

    // 2) Source-versioned report snapshots intersecting the reopened
    //    window — temporal manifests are append-only, so the
    //    invalidation is recorded here, never applied there.
    if rows::table_exists(tx, "temporal_snapshot_manifests").await? {
        let manifests = tx
            .query_all(ru::stmt(
                "SELECT manifest_id::text FROM temporal_snapshot_manifests \
                 WHERE entity_id = $1::uuid \
                   AND books @> $2::jsonb \
                   AND accounting_cutoff > $3::date \
                   AND (window_from IS NULL OR window_from < $4::date)",
                vec![
                    entity_id.to_string().into(),
                    json!([{"book_id": book_id.to_string()}]).to_string().into(),
                    transitioned.start_date.to_db_string().into(),
                    transitioned.end_date.to_db_string().into(),
                ],
            ))
            .await?;
        for m in &manifests {
            let mid = ru::req_str(m, "manifest_id")?;
            let iid = rows::invalidation_id(
                command_id,
                InvalidationKind::ReportSnapshot.as_str(),
                &mid,
            );
            rows::insert_invalidation(
                tx,
                &iid,
                &entity_id,
                &book_id,
                period_id,
                InvalidationKind::ReportSnapshot.as_str(),
                &mid,
                command_id,
                Some(reason),
            )
            .await?;
            invalidations.push((
                InvalidationKind::ReportSnapshot.as_str().to_string(),
                mid,
            ));
        }
    }

    // 3) The period mark itself — dependent readers key on the epoch.
    let iid = rows::invalidation_id(
        command_id,
        InvalidationKind::PeriodMark.as_str(),
        &period_id.to_string(),
    );
    rows::insert_invalidation(
        tx,
        &iid,
        &entity_id,
        &book_id,
        period_id,
        InvalidationKind::PeriodMark.as_str(),
        &period_id.to_string(),
        command_id,
        Some(reason),
    )
    .await?;
    invalidations.push((
        InvalidationKind::PeriodMark.as_str().to_string(),
        period_id.to_string(),
    ));

    // 4) Stamp the committed run REOPENED (historical fact on the run).
    let mut reopened_run = None;
    for run in &runs {
        if run.status == RunStatus::Committed {
            rows::mark_run_reopened(tx, &run.run_id, command_id, reason).await?;
            reopened_run = Some(run.run_id);
        }
    }

    // 5) The epoch bump — dependent surfaces compare-and-flag.
    rows::bump_reopen_epoch(tx, &book_id, period_id, command_id).await?;
    let (_, reopen_epoch) = rows::get_epoch(tx, &book_id, period_id).await?;

    Ok(ReopenOutcome {
        period: transitioned,
        invalidations,
        run_id: reopened_run,
        reopen_epoch,
    })
}

/// Verify the bound approval for this reopen — called by the service
/// inside the same transaction (see `approval::verify_binding`).
pub async fn verify_reopen_binding(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    inv: &crate::finance::commands::uow::Invocation,
    approval_id: &Uuid,
    bound_digest: &str,
    observed_version: i64,
) -> Result<crate::finance::workflow::types::ApprovalRow, CloseError> {
    approval::verify_binding(
        tx,
        ctx,
        inv,
        approval_id,
        bound_digest,
        &crate::finance::workflow::types::ObservedFacts {
            source_version: Some(observed_version),
            beneficiary_revision: None,
        },
    )
    .await
    .map_err(CloseError::from)
}
