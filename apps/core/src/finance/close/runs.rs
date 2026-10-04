//! Run orchestration — `close_runs` is the aggregate every mutating
//! command serializes on (`FOR UPDATE`). Open pins the definition
//! version; evidence bindings + signoff attestations are append-only.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::context::{self, PeriodState};

use super::error::CloseError;
use super::rows;
use super::types::*;

/// `close.run.open` — create the OPEN run for (book, period) pinned to
/// the ACTIVE definition's current version. One OPEN run per
/// (book, period) is enforced by the partial unique index.
pub async fn open(
    tx: &DatabaseTransaction,
    ctx_entity: Uuid,
    ctx_book: Uuid,
    period_id: &Uuid,
    definition_id: &Uuid,
    idempotency_key: &str,
    command_id: &Uuid,
) -> Result<CloseRun, CloseError> {
    let definition = rows::get_definition(tx, definition_id)
        .await?
        .ok_or_else(|| CloseError::not_found("close_definitions", definition_id))?;
    if definition.entity_id != ctx_entity || definition.book_id != ctx_book {
        return Err(CloseError::forbidden("definition_scope"));
    }
    if definition.status != DefinitionStatus::Active {
        return Err(CloseError::forbidden(format!(
            "definition_not_active:{}",
            definition.status.as_str()
        )));
    }
    let period = context::get_fiscal_period(tx, *period_id)
        .await?
        .ok_or_else(|| CloseError::not_found("fiscal_periods", period_id))?;
    if period.book_id != ctx_book {
        return Err(CloseError::forbidden("period_scope"));
    }
    if !matches!(period.state, PeriodState::Open | PeriodState::SoftClosed) {
        return Err(CloseError::forbidden(format!(
            "period_not_open:{}",
            period.state.as_str()
        )));
    }

    let run_id = rows::run_id(&ctx_entity, &ctx_book, period_id, idempotency_key);
    if let Some(existing) = rows::get_run(tx, &run_id).await? {
        return Ok(existing); // replay dedupe onto the identical identity
    }
    if let Some(open) = rows::open_run_for_period(tx, &ctx_book, period_id).await? {
        // A different open already covers this period — not a replay.
        return Err(CloseError::idempotency_conflict("close_runs", open.run_id));
    }

    let run = CloseRun {
        run_id,
        entity_id: ctx_entity,
        book_id: ctx_book,
        fiscal_period_id: *period_id,
        definition_id: definition.definition_id,
        definition_version: definition.version,
        status: RunStatus::Open,
        commit_snapshot_id: None,
        committed_command_id: None,
        reopened_command_id: None,
        reopen_reason: None,
        row_version: 1,
    };
    let inserted = rows::insert_run(tx, &run, command_id).await?;
    if !inserted {
        // Lost the partial-unique race under the serializing insert.
        return Err(CloseError::retryable("open_run_conflict"));
    }
    Ok(run)
}

/// `close.evidence.attach` — bind an in-scope evidence object to the
/// run (optionally to a `check_key`), then append the P9 evidence_links
/// edge into this command's receipt.
pub async fn attach_evidence(
    tx: &DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    run_id: &Uuid,
    evidence_id: &Uuid,
    check_key: Option<&str>,
    command_id: &Uuid,
    inv_principal: &(String, Uuid),
) -> Result<bool, CloseError> {
    let run = lock_open_run(tx, run_id, ctx.entity_id()).await?;
    if let Some(key) = check_key {
        // The key must exist in the run's pinned check set — an
        // attachment to a phantom check is a wiring error, not evidence.
        let checks = rows::list_checks(tx, &run.definition_id, run.definition_version).await?;
        if !checks.iter().any(|c| c.check_key == key) {
            return Err(CloseError::forbidden(format!("check_key_unknown:{key}")));
        }
    }
    if !rows::evidence_exists_in_scope(tx, &ctx.entity_id(), evidence_id).await? {
        return Err(CloseError::not_found("evidence_objects", evidence_id));
    }
    let (pk, pid) = inv_principal;
    let inserted = rows::insert_run_evidence(
        tx,
        run_id,
        evidence_id,
        check_key,
        "SUPPORTING",
        pk,
        pid,
        command_id,
    )
    .await?;
    if inserted {
        // The P9 edge — the attach command's receipt cites the object.
        crate::finance::evidence::links::append(
            tx,
            ctx,
            &crate::finance::evidence::types::LinkInput {
                evidence_id: *evidence_id,
                link_kind: crate::finance::evidence::types::LinkKind::Supporting,
                target_kind: crate::finance::evidence::types::TargetKind::CommandReceipt,
                target_id: *command_id,
                effect_index: None,
                detail: serde_json::json!({
                    "close_run_id": run_id.to_string(),
                    "check_key": check_key,
                }),
            },
        )
        .await
        .map_err(CloseError::from)?;
    }
    Ok(inserted)
}

/// `close.signoff.record` — append a signoff bound to a snapshot of
/// this run. The run row lock serializes attestation writes.
#[allow(clippy::too_many_arguments)]
pub async fn record_signoff(
    tx: &DatabaseTransaction,
    ctx_entity: Uuid,
    run_id: &Uuid,
    snapshot_id: &Uuid,
    role: &str,
    note: Option<&str>,
    principal_kind: &str,
    principal_id: &Uuid,
    command_id: &Uuid,
) -> Result<(Uuid, bool), CloseError> {
    let run = lock_open_run(tx, run_id, ctx_entity).await?;
    if role.trim().is_empty() || role.len() > 64 {
        return Err(CloseError::forbidden("role_bound"));
    }
    if note.map(|n| n.len() > 1024).unwrap_or(false) {
        return Err(CloseError::forbidden("note_bound"));
    }
    // The snapshot must belong to this run and be a caller-visible
    // (non-commit) one — signoffs attest an observed readiness set.
    let snapshots = rows::snapshots_for_run(tx, run_id).await?;
    let snap = snapshots
        .iter()
        .find(|s| &s.snapshot_id == snapshot_id)
        .ok_or_else(|| CloseError::not_found("close_readiness_snapshots", snapshot_id))?;
    if snap.for_commit {
        return Err(CloseError::forbidden("signoff_on_commit_snapshot"));
    }
    let signoff_id = rows::signoff_id(run_id, snapshot_id, principal_id, role);
    let inserted = rows::insert_signoff(
        tx,
        &signoff_id,
        &run.run_id,
        snapshot_id,
        role,
        note,
        principal_kind,
        principal_id,
        command_id,
    )
    .await?;
    Ok((signoff_id, inserted))
}

/// Lock an OPEN run `FOR UPDATE` under the entity scope — every
/// mutating run command funnels through this serializer.
pub async fn lock_open_run(
    tx: &DatabaseTransaction,
    run_id: &Uuid,
    entity_id: Uuid,
) -> Result<CloseRun, CloseError> {
    let run = rows::get_run_for_update(tx, run_id)
        .await?
        .ok_or_else(|| CloseError::not_found("close_runs", run_id))?;
    if run.entity_id != entity_id {
        return Err(CloseError::not_found("close_runs", run_id));
    }
    if run.status != RunStatus::Open {
        return Err(CloseError::forbidden(format!(
            "run_not_open:{}",
            run.status.as_str()
        )));
    }
    Ok(run)
}
