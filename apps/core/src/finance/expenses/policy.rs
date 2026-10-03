//! The lane's approved rate configuration — versioned, effective-dated
//! `expense_policy_profiles` + `expense_policy_rates` rows under
//! `policy:manage`. Mileage/per-diem claim lines resolve their amount as
//! `quantity × effective rate` at registration from the entity's ACTIVE
//! profile — never a model-generated constant.
//!
//! These profiles supply the *rate facts*; the authorization-shaped
//! approve/deny decision is the P10 policy set evaluated at submit
//! (`workflow::policy`), which may cite the profile revision as a fact.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::AccountingDate;

use super::digest;
use super::error::ExpenseError;
use super::rows;
use super::types::*;

/// The rate row effective under the entity's ACTIVE profile for (kind,
/// category, date) — `None` when unconfigured (the caller refuses the
/// line rather than inventing a rate).
pub async fn resolve_active_rate(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    rate_kind: RateKind,
    category: Option<&str>,
    on_date: &AccountingDate,
) -> Result<Option<PolicyRate>, ExpenseError> {
    let profile = match rows::active_profile(tx, entity_id).await? {
        Some(p) => p,
        None => return Ok(None),
    };
    rows::resolve_rate(
        tx,
        entity_id,
        &profile.profile_id,
        rate_kind,
        category,
        on_date,
    )
    .await
}

pub struct UpsertOutcome {
    pub profile: PolicyProfile,
    pub rate_count: usize,
    pub activated: bool,
}

/// `expenses.policy.upsert` — append a new revision of a named profile
/// with its rate rows; `activate = true` atomically retires the
/// previous ACTIVE profile and marks this revision ACTIVE.
pub async fn upsert(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &PolicyUpsertSpec,
) -> Result<UpsertOutcome, ExpenseError> {
    let entity_id = ctx.entity_id();
    let name = spec.name.trim().to_string();
    if name.is_empty() || name.len() > MAX_REFERENCE_LEN {
        return Err(ExpenseError::forbidden("profile_name_invalid"));
    }
    let revision = rows::next_profile_revision(tx, &entity_id, &name).await?;

    for (i, r) in spec.rates.iter().enumerate() {
        if r.unit.trim().is_empty() || r.unit.len() > 16 {
            return Err(ExpenseError::forbidden("rate_unit_invalid"));
        }
        let rate: rust_decimal::Decimal = r
            .rate
            .parse()
            .map_err(|_| ExpenseError::forbidden("rate_malformed"))?;
        if rate <= rust_decimal::Decimal::ZERO {
            return Err(ExpenseError::forbidden("rate_positive_required"));
        }
        crate::finance::context::CurrencyCode::parse(&r.currency).map_err(ExpenseError::from)?;
        if let Some(to) = &r.effective_to {
            if *to <= r.effective_from {
                return Err(ExpenseError::forbidden(format!(
                    "rate_window_invalid:{}",
                    i + 1
                )));
            }
        }
        if let Some(c) = &r.category {
            if c.trim().is_empty() {
                return Err(ExpenseError::forbidden("rate_category_invalid"));
            }
        }
    }

    let profile = rows::insert_profile(
        tx,
        &PolicyProfile {
            profile_id: digest::profile_identity(&entity_id, &name, revision),
            entity_id,
            name: name.clone(),
            revision,
            status: ProfileStatus::Draft,
            description: spec.description.clone(),
            activated_at: None,
            created_command_id: inv.command_id,
            created_at: None,
            row_version: 1,
        },
    )
    .await?;

    for r in &spec.rates {
        rows::insert_rate(
            tx,
            &PolicyRate {
                rate_id: digest::rate_identity(
                    &profile.profile_id,
                    r.rate_kind.as_str(),
                    r.category.as_deref().unwrap_or(""),
                    &r.effective_from.to_db_string(),
                ),
                entity_id,
                profile_id: profile.profile_id,
                rate_kind: r.rate_kind,
                category: r.category.clone(),
                currency: r.currency.clone(),
                rate: r.rate.parse().expect("validated above"),
                unit: r.unit.trim().to_uppercase(),
                effective_from: r.effective_from,
                effective_to: r.effective_to,
                row_version: 1,
            },
        )
        .await?;
    }

    let (profile, activated) = if spec.activate {
        (activate_inner(tx, &profile).await?, true)
    } else {
        (profile, false)
    };

    Ok(UpsertOutcome {
        profile,
        rate_count: spec.rates.len(),
        activated,
    })
}

/// `expenses.policy.activate` — mark a DRAFT profile ACTIVE and retire
/// every other ACTIVE profile for the entity in the same transaction.
pub async fn activate(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    spec: &PolicyActivateSpec,
) -> Result<PolicyProfile, ExpenseError> {
    let entity_id = ctx.entity_id();
    let profile = rows::get_profile_for_update(tx, &entity_id, &spec.profile_id)
        .await?
        .ok_or_else(|| ExpenseError::not_found("expense_policy_profiles", spec.profile_id))?;
    activate_inner(tx, &profile).await
}

async fn activate_inner(
    tx: &DatabaseTransaction,
    profile: &PolicyProfile,
) -> Result<PolicyProfile, ExpenseError> {
    // Retire every other ACTIVE profile first so the unique index never
    // sees two actives inside the transaction.
    rows::retire_other_profiles(tx, &profile.entity_id, &profile.profile_id).await?;
    rows::activate_profile(tx, profile).await
}
