//! Time and cost entry handlers. The central rule — *time is not money
//! until priced* — is enforced by CHECK constraints AND the code path:
//! `create_time` inserts hours with `priced_*` columns provably NULL;
//! `price_time` resolves the APPROVED rate version effective at
//! `work_date`, multiplies hours × unit_price (exact Decimal), and
//! stamps the version lineage write-once (the guard trigger blocks any
//! re-price). `billed` hooks let a downstream billing lane flip
//! `billed_state` and carry the posting ref.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

use super::digest;
use super::error::ProjectsError;
use super::rows;
use super::types::*;

async fn check_project_open(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    project_id: &Uuid,
) -> Result<Project, ProjectsError> {
    let project = rows::get_project(tx, &ctx.entity_id(), project_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("project", project_id))?;
    if !matches!(
        project.lifecycle,
        ProjectLifecycle::Active | ProjectLifecycle::OnHold
    ) {
        return Err(ProjectsError::forbidden(format!(
            "project_not_open:{}",
            project.lifecycle.as_str()
        )));
    }
    Ok(project)
}

/// `projects.time.create` — an operational hour entry. **No monetary
/// value is written**: pricing is a separate gated step.
pub async fn create_time(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TimeEntryCreateSpec,
) -> Result<TimeEntry, ProjectsError> {
    let project = check_project_open(tx, ctx, &spec.project_id).await?;
    if spec.hours <= Decimal::ZERO {
        return Err(ProjectsError::forbidden("hours_nonpositive"));
    }
    let classification = BillableClassification::parse(&spec.classification)
        .ok_or_else(|| ProjectsError::forbidden("classification_invalid"))?;
    const WORKER_KINDS: [&str; 2] = ["USER", "SERVICE_PRINCIPAL"];
    let mut worker_kind = spec.worker_kind.trim().to_string();
    if worker_kind.is_empty() {
        worker_kind = "USER".to_string();
    }
    if !WORKER_KINDS.contains(&worker_kind.as_str()) {
        return Err(ProjectsError::forbidden("worker_kind_invalid"));
    }
    if spec.rate_key.trim().is_empty() {
        return Err(ProjectsError::forbidden("rate_key_invalid"));
    }
    if let Some(cc) = spec.cost_center_id {
        rows::get_cost_center(tx, &ctx.entity_id(), &cc)
            .await?
            .ok_or_else(|| ProjectsError::not_found("cost_center", cc))?;
    }
    let _ = project;
    let entry = TimeEntry {
        time_entry_id: digest::time_entry_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        project_id: spec.project_id,
        cost_center_id: spec.cost_center_id,
        worker_principal_id: spec.worker_principal_id,
        worker_kind,
        rate_key: spec.rate_key.trim().to_string(),
        work_date: spec.work_date,
        hours: spec.hours,
        classification,
        lifecycle: TimeEntryLifecycle::Draft,
        rate_profile_id: None,
        rate_version_no: None,
        unit_price: None,
        priced_amount: None,
        priced_at: None,
        priced_command_id: None,
        billed_state: BilledState::Unbilled,
        billed_ref: None,
        billed_command_id: None,
        memo: spec.memo.clone(),
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    rows::insert_time_entry(tx, &entry).await
}

/// `projects.time.price` — price an APPROVED time entry under the
/// APPROVED rate version effective at `work_date`. The pricing snapshot
/// (profile + version_no + unit_price + amount) is write-once: the row
/// guard blocks a second `price` call, so a rate change never
/// retro-rewrites a priced entry.
pub async fn price_time(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &TimeEntryPriceSpec,
) -> Result<TimeEntry, ProjectsError> {
    let mut entry = rows::get_time_entry_for_update(tx, &ctx.entity_id(), &spec.time_entry_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("time_entry", spec.time_entry_id))?;
    if entry.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "time_entry",
            spec.time_entry_id,
        ));
    }
    if entry.lifecycle != TimeEntryLifecycle::Approved {
        return Err(ProjectsError::forbidden(format!(
            "time_entry_not_pricable:{}",
            entry.lifecycle.as_str()
        )));
    }
    let project = rows::get_project(tx, &ctx.entity_id(), &entry.project_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("project", entry.project_id))?;
    let profile_id = spec
        .rate_profile_id
        .or(entry.rate_profile_id)
        .or(project.default_rate_profile_id)
        .ok_or_else(|| ProjectsError::forbidden("rate_profile_unbound"))?;
    let version = rows::approved_version_at(tx, &profile_id, &entry.work_date)
        .await?
        .ok_or_else(|| ProjectsError::forbidden("rate_version_none"))?;
    let unit_price = rows::rate_line_price(tx, &version.rate_version_id, &entry.rate_key)
        .await?
        .ok_or_else(|| ProjectsError::forbidden("rate_key_unpriced"))?;
    entry.rate_profile_id = Some(profile_id);
    entry.rate_version_no = Some(version.version_no);
    entry.unit_price = Some(unit_price);
    entry.priced_amount = Some(entry.hours * unit_price);
    entry.priced_at = Some(chrono::Utc::now());
    entry.priced_command_id = Some(inv.command_id);
    rows::price_time_entry(tx, &entry, spec.expected_version).await
}

/// `projects.time.transition` — APPROVE / REJECT / CANCEL.
pub async fn transition_time(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    spec: &TimeEntryTransitionSpec,
) -> Result<TimeEntry, ProjectsError> {
    let mut entry = rows::get_time_entry_for_update(tx, &ctx.entity_id(), &spec.time_entry_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("time_entry", spec.time_entry_id))?;
    if entry.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "time_entry",
            spec.time_entry_id,
        ));
    }
    let next = match spec.transition.as_str() {
        "APPROVE" => TimeEntryLifecycle::Approved,
        "REJECT" => TimeEntryLifecycle::Rejected,
        "CANCEL" => TimeEntryLifecycle::Cancelled,
        other => {
            return Err(ProjectsError::forbidden(format!(
                "transition_invalid:{other}"
            )))
        }
    };
    let legal = matches!(
        (entry.lifecycle, next),
        (TimeEntryLifecycle::Draft, _)
            | (
                TimeEntryLifecycle::Approved,
                TimeEntryLifecycle::Rejected | TimeEntryLifecycle::Cancelled
            )
    );
    if !legal {
        return Err(ProjectsError::forbidden(format!(
            "time_entry_transition:{}->{}",
            entry.lifecycle.as_str(),
            next.as_str()
        )));
    }
    entry.lifecycle = next;
    rows::update_time_entry_lifecycle(tx, &entry, spec.expected_version).await
}

/// `projects.entry.mark_billed` — the downstream billing lane flips
/// `billed_state` on a PRICED time entry or APPROVED cost entry.
/// `entry_kind` selects `"TIME_ENTRY"` or `"COST_ENTRY"`; the write is
/// write-once (billed_state stays UNBILLED otherwise).
pub async fn mark_billed(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &EntryBillingSpec,
) -> Result<(), ProjectsError> {
    match spec.entry_kind.as_str() {
        "TIME_ENTRY" => {
            let entry = rows::get_time_entry_for_update(tx, &ctx.entity_id(), &spec.entry_id)
                .await?
                .ok_or_else(|| ProjectsError::not_found("time_entry", spec.entry_id))?;
            if entry.lifecycle != TimeEntryLifecycle::Priced {
                return Err(ProjectsError::forbidden(format!(
                    "time_entry_not_billable:{}",
                    entry.lifecycle.as_str()
                )));
            }
            rows::mark_time_billed(
                tx,
                &entry,
                &spec.billed_ref,
                &inv.command_id,
                entry.row_version,
            )
            .await?;
        }
        "COST_ENTRY" => {
            let entry = rows::get_cost_entry_for_update(tx, &ctx.entity_id(), &spec.entry_id)
                .await?
                .ok_or_else(|| ProjectsError::not_found("cost_entry", spec.entry_id))?;
            if entry.lifecycle != CostEntryLifecycle::Approved {
                return Err(ProjectsError::forbidden(format!(
                    "cost_entry_not_billable:{}",
                    entry.lifecycle.as_str()
                )));
            }
            rows::mark_cost_billed(
                tx,
                &entry,
                &spec.billed_ref,
                &inv.command_id,
                entry.row_version,
            )
            .await?;
        }
        other => return Err(ProjectsError::forbidden(format!("entry_kind:{other}"))),
    }
    Ok(())
}

/// `projects.cost.create` — a supplier/other cost on a project,
/// dedupe-keyed so retries converge.
pub async fn create_cost(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CostEntryCreateSpec,
) -> Result<CostEntry, ProjectsError> {
    let project = check_project_open(tx, ctx, &spec.project_id).await?;
    if spec.amount <= Decimal::ZERO {
        return Err(ProjectsError::forbidden("amount_nonpositive"));
    }
    if spec.currency != project.currency {
        return Err(ProjectsError::forbidden(format!(
            "currency_mismatch:{}",
            project.currency
        )));
    }
    let classification = BillableClassification::parse(&spec.classification)
        .ok_or_else(|| ProjectsError::forbidden("classification_invalid"))?;
    if spec.dedupe_key.trim().is_empty() {
        return Err(ProjectsError::forbidden("dedupe_key_invalid"));
    }
    if let Some(existing) =
        rows::get_cost_entry_by_dedupe(tx, &ctx.entity_id(), &spec.project_id, &spec.dedupe_key)
            .await?
    {
        if existing.amount != spec.amount || existing.entry_date != spec.entry_date {
            return Err(ProjectsError::idempotency_conflict(
                "proj_cost_entries",
                &spec.dedupe_key,
            ));
        }
        return Ok(existing);
    }
    if let Some(cc) = spec.cost_center_id {
        rows::get_cost_center(tx, &ctx.entity_id(), &cc)
            .await?
            .ok_or_else(|| ProjectsError::not_found("cost_center", cc))?;
    }
    let entry = CostEntry {
        cost_entry_id: digest::cost_entry_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        project_id: spec.project_id,
        cost_center_id: spec.cost_center_id,
        supplier_party_id: spec.supplier_party_id,
        entry_date: spec.entry_date,
        description: spec.description.clone(),
        currency: spec.currency.clone(),
        amount: spec.amount,
        classification,
        lifecycle: CostEntryLifecycle::Recorded,
        billed_state: BilledState::Unbilled,
        billed_ref: None,
        billed_command_id: None,
        dedupe_key: spec.dedupe_key.clone(),
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    rows::insert_cost_entry(tx, &entry).await
}

/// `projects.cost.transition` — APPROVE / CANCEL.
pub async fn transition_cost(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    spec: &CostEntryTransitionSpec,
) -> Result<CostEntry, ProjectsError> {
    let mut entry = rows::get_cost_entry_for_update(tx, &ctx.entity_id(), &spec.cost_entry_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("cost_entry", spec.cost_entry_id))?;
    if entry.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "cost_entry",
            spec.cost_entry_id,
        ));
    }
    let next = match spec.transition.as_str() {
        "APPROVE" => CostEntryLifecycle::Approved,
        "CANCEL" => CostEntryLifecycle::Cancelled,
        other => {
            return Err(ProjectsError::forbidden(format!(
                "transition_invalid:{other}"
            )))
        }
    };
    if entry.lifecycle != CostEntryLifecycle::Recorded {
        return Err(ProjectsError::forbidden(format!(
            "cost_entry_terminal:{}",
            entry.lifecycle.as_str()
        )));
    }
    entry.lifecycle = next;
    rows::update_cost_entry_lifecycle(tx, &entry, spec.expected_version).await
}
