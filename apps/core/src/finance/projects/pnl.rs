//! Project P&L projection — three labeled buckets, never blended:
//! **posted** (frozen facts: ISSUED draft revenue + billed entries),
//! **committed** (live COMMITTED holds), **forecast** (unbilled priced
//! pipeline + latest WIP valuation + expected recurring amounts).
//! Privacy: the aggregate projection is `party:read`-gated at the
//! service layer; per-worker detail (`worker_breakdown`) requires
//! `audit:read`.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::AccountingDate;

use super::error::ProjectsError;
use super::recurring;
use super::rows;
use super::types::*;

/// The posted-facts bucket (revenue from ISSUED generated drafts;
/// cost = entries consumed into a bill).
#[derive(Debug, Clone)]
pub struct PnlPosted {
    pub revenue: Decimal,
    pub cost: Decimal,
    pub margin: Decimal,
}

/// The commitments bucket (live holds only — never blended with posted).
#[derive(Debug, Clone)]
pub struct PnlCommitted {
    pub open_commitments: Decimal,
    pub open_count: i64,
}

/// The forecast bucket (pipeline + policy valuation + recurring
/// expectation — labeled forecast, not fact).
#[derive(Debug, Clone)]
pub struct PnlForecast {
    pub unbilled_priced: Decimal,
    pub wip_amount: Option<Decimal>,
    pub recurring_expected: Decimal,
}

/// The whole labeled projection.
#[derive(Debug, Clone)]
pub struct ProjectPnl {
    pub project_id: Uuid,
    pub code: String,
    pub currency: String,
    pub as_of: AccountingDate,
    pub posted: PnlPosted,
    pub committed: PnlCommitted,
    pub forecast: PnlForecast,
    pub budgets: Vec<ProjectBudget>,
}

/// `projects.pnl` — the aggregate projection (capability gate in
/// `service.rs`). Posted revenue counts ISSUED draft headers only —
/// generated-but-unissued drafts stay out of posted and contribute to
/// forecast via their template's next expected amount.
pub async fn project_pnl(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    project_id: &Uuid,
    as_of: &AccountingDate,
) -> Result<ProjectPnl, ProjectsError> {
    let project = rows::get_project(tx, &ctx.entity_id(), project_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("project", project_id))?;
    let entity = ctx.entity_id();
    let revenue = rows::posted_revenue_total(tx, &entity, project_id).await?;
    let billed_cost = rows::billed_cost_total(tx, &entity, project_id, Some(as_of)).await?;
    let billed_time = rows::billed_time_value(tx, &entity, project_id, Some(as_of)).await?;
    let posted_cost = billed_cost + billed_time;
    let open = rows::open_commitment_total(tx, &entity, project_id).await?;
    let unbilled = rows::unbilled_priced_total(tx, &entity, project_id).await?;
    let wip = rows::latest_wip_evaluation(tx, &entity, project_id)
        .await?
        .map(|e| e.wip_amount);
    let recurring_expected = expected_recurring(tx, &entity, project_id, as_of).await?;
    Ok(ProjectPnl {
        project_id: *project_id,
        code: project.code.clone(),
        currency: project.currency.clone(),
        as_of: *as_of,
        posted: PnlPosted {
            revenue,
            cost: posted_cost,
            margin: revenue - posted_cost,
        },
        committed: PnlCommitted {
            open_commitments: open,
            open_count: 0,
        },
        forecast: PnlForecast {
            unbilled_priced: unbilled,
            wip_amount: wip,
            recurring_expected,
        },
        budgets: rows::project_budgets(tx, &entity, project_id).await?,
    })
}

/// Σ expected amount of the next period for each ACTIVE template —
/// computed through the same `expected_amount` rule generation uses
/// (proration + escalation), so forecast and generation agree. A
/// METERED template contributes zero (no usage recorded for a future
/// period — a forecast, not a fact).
async fn expected_recurring(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    project_id: &Uuid,
    as_of: &AccountingDate,
) -> Result<Decimal, ProjectsError> {
    let mut total = Decimal::ZERO;
    for t in rows::project_templates(tx, entity_id, project_id)
        .await?
        .into_iter()
        .filter(|t| t.lifecycle == RecurTemplateLifecycle::Active)
    {
        let count = rows::materialized_count(tx, &t.template_id).await?;
        let next_start = if count > 0 {
            // Next period after the latest materialized occurrence.
            let last = rows::due_occurrences(tx, entity_id, &t.template_id, as_of)
                .await?
                .into_iter()
                .last();
            match last {
                Some(o) => recurring::advance(&o.period_start, t.frequency),
                None => t.start_date,
            }
        } else {
            t.start_date
        };
        let version = match rows::version_at(tx, &t.template_id, &next_start).await? {
            Some(v) => v,
            None => continue,
        };
        let synthetic = RecurOccurrence {
            occurrence_id: Uuid::nil(),
            entity_id: *entity_id,
            template_id: t.template_id,
            occurrence_key: recurring::occurrence_key(&next_start),
            period_start: next_start,
            period_end: recurring::period_end(&next_start, t.frequency),
            occurrence_index: count,
            template_version_no: Some(version.version_no),
            state: OccurrenceState::Pending,
            draft_header_id: None,
            approval_id: None,
            expected_amount: None,
            currency: None,
            job_id: None,
            failure_reason: None,
            generated_command_id: None,
            generated_at: None,
            created_command_id: Uuid::nil(),
            created_at: None,
            updated_at: None,
            row_version: 1,
        };
        total += recurring::expected_amount(tx, &t, &synthetic, &version).await?;
    }
    Ok(total)
}

/// `projects.pnl.worker` — per-worker time totals. Privacy-gated: only
/// callable under the `audit:read` capability (enforced in
/// `service.rs`); aggregated reporting never exposes worker ids.
pub async fn worker_breakdown(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    project_id: &Uuid,
) -> Result<Vec<(Uuid, String, Decimal, Decimal)>, ProjectsError> {
    rows::get_project(tx, &ctx.entity_id(), project_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("project", project_id))?;
    rows::worker_time_totals(tx, &ctx.entity_id(), project_id).await
}
