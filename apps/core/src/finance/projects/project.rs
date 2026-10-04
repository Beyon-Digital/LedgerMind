//! Project aggregate handlers — create/transition for projects, cost
//! centers, and milestones, plus the P04 dimension mapping (each
//! project registers a `PROJECT:<code>` dimension value and carries the
//! `{PROJECT, COST_CENTER?}` dimension set so downstream postings can
//! attribute the project axis).

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::digest::MemberSpec;
use crate::finance::context::dimensions;

use super::digest;
use super::error::ProjectsError;
use super::rows;
use super::rowutil::stmt;
use super::types::*;

/// The canonical P04 dimension code the lane maps projects into.
pub const PROJECT_DIMENSION: &str = "PROJECT";
/// The canonical P04 dimension code cost centers map into.
pub const COST_CENTER_DIMENSION: &str = "COST_CENTER";

/// Ensure a dimension definition + value exist for this entity —
/// idempotent, inside the caller's tx. The lane owns the mapping
/// semantics; P04 owns the tables.
async fn ensure_dimension_value(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    dimension_code: &str,
    dimension_name: &str,
    value_code: &str,
    value_label: &str,
) -> Result<(), ProjectsError> {
    tx.execute(stmt(
        "INSERT INTO dimension_definitions (entity_id, code, name) \
         VALUES ($1::uuid, $2, $3) ON CONFLICT (entity_id, code) DO NOTHING",
        vec![
            entity_id.to_string().into(),
            dimension_code.into(),
            dimension_name.into(),
        ],
    ))
    .await?;
    tx.execute(stmt(
        "INSERT INTO dimension_values (entity_id, dimension_id, code, label) \
         SELECT $1::uuid, d.id, $3, $4 FROM dimension_definitions d \
         WHERE d.entity_id = $1::uuid AND d.code = $2 \
         ON CONFLICT (dimension_id, code) DO NOTHING",
        vec![
            entity_id.to_string().into(),
            dimension_code.into(),
            value_code.into(),
            value_label.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// `projects.cost_center.create` — a cost-center master row plus its
/// `COST_CENTER:<code>` dimension value registration.
pub async fn create_cost_center(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CostCenterCreateSpec,
) -> Result<CostCenter, ProjectsError> {
    let code = spec.code.trim().to_string();
    if code.is_empty() || code.len() > 64 {
        return Err(ProjectsError::forbidden("cost_center_code_invalid"));
    }
    let name = spec.name.trim().to_string();
    if name.is_empty() || name.len() > 255 {
        return Err(ProjectsError::forbidden("cost_center_name_invalid"));
    }
    if let Some(existing) = rows::get_cost_center_by_code(tx, &ctx.entity_id(), &code).await? {
        // Same code — if the material matches this is a converged
        // retry; otherwise the code is taken.
        if existing.name == name && existing.manager_id == spec.manager_id {
            return Ok(existing);
        }
        return Err(ProjectsError::idempotency_conflict(
            "proj_cost_centers",
            code,
        ));
    }
    ensure_dimension_value(
        tx,
        &ctx.entity_id(),
        COST_CENTER_DIMENSION,
        "Cost center",
        &code,
        &name,
    )
    .await?;
    let cc = CostCenter {
        cost_center_id: digest::cost_center_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        code,
        name,
        manager_id: spec.manager_id,
        lifecycle: CostCenterLifecycle::Active,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    rows::insert_cost_center(tx, &cc).await
}

/// `projects.project.create` — the project aggregate plus its P04
/// dimension mapping ({PROJECT:<code>} [+ {COST_CENTER:<cc>}]).
pub async fn create(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ProjectCreateSpec,
) -> Result<Project, ProjectsError> {
    let code = spec.code.trim().to_string();
    if code.is_empty() || code.len() > 64 {
        return Err(ProjectsError::forbidden("project_code_invalid"));
    }
    let name = spec.name.trim().to_string();
    if name.is_empty() || name.len() > 255 {
        return Err(ProjectsError::forbidden("project_name_invalid"));
    }
    crate::finance::context::CurrencyCode::parse(&spec.currency).map_err(ProjectsError::from)?;
    let privacy = ProjectPrivacy::parse(&spec.privacy)
        .ok_or_else(|| ProjectsError::forbidden("privacy_invalid"))?;
    if let (Some(s), Some(e)) = (&spec.start_date, &spec.end_date) {
        if e.naive() < s.naive() {
            return Err(ProjectsError::forbidden("period_inverted"));
        }
    }
    if let Some(cc_id) = spec.cost_center_id {
        let cc = rows::get_cost_center(tx, &ctx.entity_id(), &cc_id)
            .await?
            .ok_or_else(|| ProjectsError::not_found("cost_center", cc_id))?;
        if cc.lifecycle != CostCenterLifecycle::Active {
            return Err(ProjectsError::forbidden("cost_center_inactive"));
        }
    }
    if let Some(rp) = spec.default_rate_profile_id {
        rows::get_rate_profile(tx, &ctx.entity_id(), &rp)
            .await?
            .ok_or_else(|| ProjectsError::not_found("rate_profile", rp))?;
    }
    // Dimension mapping: the project registers PROJECT:<code> and (when
    // present) COST_CENTER:<cc code>, then carries the dimension set.
    ensure_dimension_value(
        tx,
        &ctx.entity_id(),
        PROJECT_DIMENSION,
        "Project",
        &code,
        &name,
    )
    .await?;
    let mut members = vec![MemberSpec {
        dimension_code: PROJECT_DIMENSION.to_string(),
        value_code: code.clone(),
    }];
    if let Some(cc_id) = spec.cost_center_id {
        let cc = rows::get_cost_center(tx, &ctx.entity_id(), &cc_id)
            .await?
            .ok_or_else(|| ProjectsError::not_found("cost_center", cc_id))?;
        members.push(MemberSpec {
            dimension_code: COST_CENTER_DIMENSION.to_string(),
            value_code: cc.code.clone(),
        });
    }
    let set = dimensions::ensure_dimension_set(tx, ctx.entity_id(), &members)
        .await
        .map_err(ProjectsError::from)?;
    let project = Project {
        project_id: digest::project_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        book_id: spec.book_id.or_else(|| ctx.book_id()),
        code,
        name,
        customer_party_id: spec.customer_party_id,
        cost_center_id: spec.cost_center_id,
        dimension_set_id: Some(set.id),
        default_rate_profile_id: spec.default_rate_profile_id,
        currency: spec.currency.clone(),
        start_date: spec.start_date,
        end_date: spec.end_date,
        lifecycle: ProjectLifecycle::Draft,
        privacy,
        event_seq: 0,
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    let project = rows::insert_project(tx, &project).await?;
    // One event always pairs with one row update (row_version + event_seq
    // advance together under the guard trigger).
    let project = rows::update_project(tx, &project, project.row_version).await?;
    rows::insert_project_event(
        tx,
        &ctx.entity_id(),
        &project.project_id,
        project.event_seq,
        ProjectEventKind::Created,
        &serde_json::json!({
            "code": project.code,
            "privacy": project.privacy.as_str(),
            "dimension_set_id": project.dimension_set_id.map(|v| v.to_string()),
        }),
        &inv.command_id,
        &digest::project_event_identity(&inv.command_id, "created"),
    )
    .await?;
    Ok(project)
}

/// `projects.project.transition` — lifecycle moves (ACTIVATE/HOLD/
/// RESUME/CLOSE/CANCEL) under optimistic version + the row's matrix.
pub async fn transition(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ProjectTransitionSpec,
) -> Result<Project, ProjectsError> {
    let mut project = rows::get_project_for_update(tx, &ctx.entity_id(), &spec.project_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("project", spec.project_id))?;
    if project.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict("project", spec.project_id));
    }
    let (next, event) = match spec.transition.as_str() {
        "ACTIVATE" => (ProjectLifecycle::Active, ProjectEventKind::Activated),
        "HOLD" => (ProjectLifecycle::OnHold, ProjectEventKind::Held),
        "RESUME" => (ProjectLifecycle::Active, ProjectEventKind::Resumed),
        "CLOSE" => (ProjectLifecycle::Closed, ProjectEventKind::Closed),
        "CANCEL" => (ProjectLifecycle::Cancelled, ProjectEventKind::Cancelled),
        other => {
            return Err(ProjectsError::forbidden(format!(
                "transition_invalid:{other}"
            )))
        }
    };
    let legal = matches!(
        (project.lifecycle, next),
        (
            ProjectLifecycle::Draft,
            ProjectLifecycle::Active | ProjectLifecycle::Cancelled
        ) | (
            ProjectLifecycle::Active,
            ProjectLifecycle::OnHold | ProjectLifecycle::Closed | ProjectLifecycle::Cancelled,
        ) | (
            ProjectLifecycle::OnHold,
            ProjectLifecycle::Active | ProjectLifecycle::Closed | ProjectLifecycle::Cancelled,
        )
    );
    if !legal {
        return Err(ProjectsError::forbidden(format!(
            "project_transition:{}->{}",
            project.lifecycle.as_str(),
            next.as_str()
        )));
    }
    project.lifecycle = next;
    let updated = rows::update_project(tx, &project, spec.expected_version).await?;
    rows::insert_project_event(
        tx,
        &ctx.entity_id(),
        &project.project_id,
        updated.event_seq,
        event,
        &serde_json::json!({
            "transition": spec.transition,
            "to": next.as_str(),
        }),
        &inv.command_id,
        &digest::project_event_identity(&inv.command_id, &spec.transition.to_lowercase()),
    )
    .await?;
    Ok(updated)
}

/// `projects.milestone.create` — plan row on the project.
pub async fn create_milestone(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &MilestoneCreateSpec,
) -> Result<Milestone, ProjectsError> {
    let project = rows::get_project(tx, &ctx.entity_id(), &spec.project_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("project", spec.project_id))?;
    if project.lifecycle.is_terminal() {
        return Err(ProjectsError::forbidden(format!(
            "project_terminal:{}",
            project.lifecycle.as_str()
        )));
    }
    if spec.seq <= 0 {
        return Err(ProjectsError::forbidden("milestone_seq_invalid"));
    }
    let name = spec.name.trim().to_string();
    if name.is_empty() || name.len() > 255 {
        return Err(ProjectsError::forbidden("milestone_name_invalid"));
    }
    if let Some(amount) = spec.amount {
        if amount < rust_decimal::Decimal::ZERO {
            return Err(ProjectsError::forbidden("milestone_amount_negative"));
        }
    }
    let milestone = Milestone {
        milestone_id: digest::milestone_identity(&spec.project_id, spec.seq),
        entity_id: ctx.entity_id(),
        project_id: spec.project_id,
        seq: spec.seq,
        name,
        due_date: spec.due_date,
        amount: spec.amount,
        currency: spec.currency.clone(),
        lifecycle: MilestoneLifecycle::Pending,
        reached_command_id: None,
        reached_at: None,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    rows::insert_milestone(tx, &milestone).await
}

/// `projects.milestone.transition` — REACH/CANCEL.
pub async fn transition_milestone(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &MilestoneTransitionSpec,
) -> Result<Milestone, ProjectsError> {
    let mut milestone = rows::get_milestone_for_update(tx, &ctx.entity_id(), &spec.milestone_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("milestone", spec.milestone_id))?;
    if milestone.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "milestone",
            spec.milestone_id,
        ));
    }
    let next = match spec.transition.as_str() {
        "REACH" => MilestoneLifecycle::Reached,
        "CANCEL" => MilestoneLifecycle::Cancelled,
        other => {
            return Err(ProjectsError::forbidden(format!(
                "transition_invalid:{other}"
            )))
        }
    };
    if milestone.lifecycle != MilestoneLifecycle::Pending {
        return Err(ProjectsError::forbidden(format!(
            "milestone_terminal:{}",
            milestone.lifecycle.as_str()
        )));
    }
    milestone.lifecycle = next;
    if next == MilestoneLifecycle::Reached {
        milestone.reached_command_id = Some(inv.command_id);
        milestone.reached_at = Some(chrono::Utc::now());
    }
    rows::update_milestone(tx, &milestone, spec.expected_version).await
}
