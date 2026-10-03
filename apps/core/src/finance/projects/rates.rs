//! Rate profiles — versioned price lists with effective windows. A
//! version must be APPROVED before any entry prices against it, and
//! APPROVED windows on one profile cannot overlap (a `work_date`
//! resolves at most one version). Versioning is strictly prospective:
//! a new version rows in alongside the old one; priced entries keep
//! the `rate_version_no` they were priced under forever.

use sea_orm::{ConnectionTrait, DatabaseTransaction};

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

use super::digest;
use super::error::ProjectsError;
use super::rows;
use super::types::*;

/// `projects.rate_profile.create` — a named profile, DRAFT.
pub async fn create_profile(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RateProfileCreateSpec,
) -> Result<RateProfile, ProjectsError> {
    let name = spec.name.trim().to_string();
    if name.is_empty() || name.len() > 255 {
        return Err(ProjectsError::forbidden("rate_profile_name_invalid"));
    }
    crate::finance::context::CurrencyCode::parse(&spec.currency).map_err(ProjectsError::from)?;
    let profile = RateProfile {
        rate_profile_id: digest::rate_profile_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        name,
        currency: spec.currency.clone(),
        lifecycle: PolicyLifecycle::Active,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    rows::insert_rate_profile(tx, &profile).await
}

/// `projects.rate_profile.retire` — ACTIVE → RETIRED; a retired profile
/// no longer accepts new versions (existing APPROVED versions still
/// resolve for their windows — prospective-only).
pub async fn retire_profile(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    rate_profile_id: &uuid::Uuid,
    expected_version: i64,
) -> Result<RateProfile, ProjectsError> {
    let profile = rows::get_rate_profile(tx, &ctx.entity_id(), rate_profile_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("rate_profile", rate_profile_id))?;
    if profile.lifecycle != PolicyLifecycle::Active {
        return Err(ProjectsError::forbidden(format!(
            "rate_profile_not_active:{}",
            profile.lifecycle.as_str()
        )));
    }
    tx.execute(super::rowutil::stmt(
        "UPDATE proj_rate_profiles SET lifecycle = 'RETIRED', \
         row_version = row_version + 1 \
         WHERE rate_profile_id = $1::uuid AND row_version = $2::bigint",
        vec![
            profile.rate_profile_id.to_string().into(),
            expected_version.into(),
        ],
    ))
    .await?;
    rows::get_rate_profile(tx, &ctx.entity_id(), &profile.rate_profile_id)
        .await?
        .ok_or_else(|| ProjectsError::dependency("profile_reread"))
}

/// `projects.rate_version.create` — a DRAFT version (lines whole) with
/// an `effective_from` window start.
pub async fn create_version(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RateVersionCreateSpec,
) -> Result<RateVersion, ProjectsError> {
    let profile = rows::get_rate_profile(tx, &ctx.entity_id(), &spec.rate_profile_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("rate_profile", spec.rate_profile_id))?;
    if profile.lifecycle == PolicyLifecycle::Retired {
        return Err(ProjectsError::forbidden("rate_profile_retired"));
    }
    if spec.lines.is_empty() {
        return Err(ProjectsError::forbidden("rate_lines_empty"));
    }
    for line in &spec.lines {
        if line.rate_key.trim().is_empty() || line.unit_price <= rust_decimal::Decimal::ZERO {
            return Err(ProjectsError::forbidden("rate_line_invalid"));
        }
    }
    if let (Some(f), Some(t)) = (Some(&spec.effective_from), &spec.effective_to) {
        if t.naive() <= f.naive() {
            return Err(ProjectsError::forbidden("window_inverted"));
        }
    }
    let version_no = rows::next_version_no(tx, &spec.rate_profile_id).await?;
    let version = RateVersion {
        rate_version_id: digest::rate_version_identity(&spec.rate_profile_id, version_no),
        entity_id: ctx.entity_id(),
        rate_profile_id: spec.rate_profile_id,
        version_no,
        effective_from: spec.effective_from,
        effective_to: spec.effective_to,
        lifecycle: RateVersionLifecycle::Draft,
        approved_command_id: None,
        approved_by_id: None,
        approved_at: None,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    let version = rows::insert_rate_version(tx, &version).await?;
    for line in spec.lines.iter() {
        let row = RateVersionLine {
            rate_line_id: digest::rate_line_identity(&version.rate_version_id, &line.rate_key),
            rate_version_id: version.rate_version_id,
            rate_key: line.rate_key.trim().to_string(),
            unit_price: line.unit_price,
        };
        rows::insert_rate_line(tx, &ctx.entity_id(), &row).await?;
    }
    Ok(version)
}

/// `projects.rate_version.transition` — APPROVE / RETIRE. APPROVE
/// enforces the window non-overlap rule among APPROVED siblings.
pub async fn transition_version(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &RateVersionTransitionSpec,
) -> Result<RateVersion, ProjectsError> {
    let mut version =
        rows::get_rate_version_for_update(tx, &ctx.entity_id(), &spec.rate_version_id)
            .await?
            .ok_or_else(|| ProjectsError::not_found("rate_version", spec.rate_version_id))?;
    if version.row_version != spec.expected_version {
        return Err(ProjectsError::version_conflict(
            "rate_version",
            spec.rate_version_id,
        ));
    }
    let next = match spec.transition.as_str() {
        "APPROVE" => RateVersionLifecycle::Approved,
        "RETIRE" => RateVersionLifecycle::Retired,
        other => {
            return Err(ProjectsError::forbidden(format!(
                "transition_invalid:{other}"
            )))
        }
    };
    match (version.lifecycle, next) {
        (RateVersionLifecycle::Draft, RateVersionLifecycle::Approved) => {
            let overlaps = rows::overlapping_approved(
                tx,
                &version.rate_profile_id,
                &version.rate_version_id,
                &version.effective_from,
                &version.effective_to,
            )
            .await?;
            if overlaps > 0 {
                return Err(ProjectsError::forbidden("rate_window_overlap"));
            }
            version.approved_command_id = Some(inv.command_id);
            version.approved_by_id = Some(ctx.principal().id());
            version.approved_at = Some(chrono::Utc::now());
        }
        (
            RateVersionLifecycle::Draft | RateVersionLifecycle::Approved,
            RateVersionLifecycle::Retired,
        ) => {}
        _ => {
            return Err(ProjectsError::forbidden(format!(
                "rate_version_transition:{}->{}",
                version.lifecycle.as_str(),
                next.as_str()
            )));
        }
    }
    version.lifecycle = next;
    rows::update_rate_version(tx, &version, spec.expected_version).await
}
