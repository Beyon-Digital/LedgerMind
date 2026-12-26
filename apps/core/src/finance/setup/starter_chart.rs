//! The country starter chart, on request (requirement 3.4).
//!
//! Provisioning seeds the chart once (`accounting::seed_starter_chart`). This
//! is the same chart for a workspace that already exists: one created before
//! its country had a chart, or one whose owner wants the country's accounts
//! after all. It adds what is missing. With `replace_unused` it also brings an
//! account that nothing has used back to the chart's name and type. An account
//! with entries, or one a posting role or bank account points at, is never
//! changed.

use serde_json::{json, Value};

use crate::accounting::charts;
use crate::db::DbRegistry;
use crate::finance::accounts::chart_plan::{self, ChartRow, PlannedRow, Policy};
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};

use super::{business_id, envelope, preferences, require_any};

/// `setup.chart.apply_starter`.
pub const OP_APPLY: &str = "setup.chart.apply_starter";

/// What the caller asked for.
#[derive(Debug, Clone, Default)]
pub struct StarterSpec {
    /// A two-letter country; `None` takes the workspace's own.
    pub country: Option<String>,
    /// Also bring unused accounts in line with the chart.
    pub replace_unused: bool,
}

/// The planner policy for a mode.
pub fn policy(replace_unused: bool) -> Policy {
    if replace_unused {
        Policy::ReplaceUnused
    } else {
        Policy::AddMissing
    }
}

/// The chart's accounts as planner rows. A starter chart says nothing about
/// parents, so none is changed.
pub fn rows(country: &str, business_type: &str) -> Vec<ChartRow> {
    charts::starter_accounts(country, business_type)
        .into_iter()
        .enumerate()
        .map(|(index, account)| ChartRow {
            row: index + 1,
            number: account.number.clone(),
            name: account.name.clone(),
            kind: account.kind.clone(),
            parent: None,
        })
        .collect()
}

fn checked_country(country: Option<&str>) -> Result<Option<String>, CommandError> {
    match country.map(str::trim) {
        None | Some("") => Ok(None),
        Some(code) if code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()) => {
            Ok(Some(code.to_ascii_uppercase()))
        }
        Some(_) => Err(CommandError::forbidden("country:two_letter_code_required")),
    }
}

async fn planned(
    tx: &sea_orm::DatabaseTransaction,
    spec: &StarterSpec,
) -> Result<
    (
        String,
        &'static str,
        Vec<PlannedRow>,
        Vec<chart_plan::ExistingAccount>,
    ),
    CommandError,
> {
    let (own_country, business_type) = preferences(tx)
        .await?
        .ok_or_else(|| CommandError::dependency("workspace_preferences_missing"))?;
    let country = checked_country(spec.country.as_deref())?.unwrap_or(own_country);
    let existing = chart_plan::load_existing(tx).await?;
    let planned = chart_plan::plan(
        &rows(&country, &business_type),
        &existing,
        policy(spec.replace_unused),
    );
    let key = charts::chart_for(&country).key.as_str();
    Ok((country, key, planned, existing))
}

/// `reads/setup/starter_chart`: what applying the chart would do, row by row.
/// Writes nothing.
pub async fn preview(
    tx: &sea_orm::DatabaseTransaction,
    spec: &StarterSpec,
) -> Result<Value, CommandError> {
    let (country, key, planned, _) = planned(tx, spec).await?;
    Ok(json!({
        "chart": key,
        "country": country,
        "replace_unused": spec.replace_unused,
        "rows": planned.iter().map(PlannedRow::to_json).collect::<Vec<_>>(),
        "counts": chart_plan::counts(&planned),
    }))
}

/// `setup.chart.apply_starter`: `journal:post`, the capability every chart
/// write takes, or `entity:manage`.
pub async fn apply(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: StarterSpec,
) -> Result<Execution, CommandError> {
    require_any(ctx, &[capability::JOURNAL_POST, capability::ENTITY_MANAGE])?;
    let country = checked_country(spec.country.as_deref())?;
    let spec = StarterSpec {
        country,
        replace_unused: spec.replace_unused,
    };
    let env = envelope(
        ctx,
        OP_APPLY,
        idempotency_key,
        json!({"country": spec.country, "replace_unused": spec.replace_unused}),
        None,
        None,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            chart_plan::lock_chart(tx).await?;
            let (country, key, planned, existing) = planned(tx, &spec).await?;
            // Only possible with `replace_unused`: retyping an unused account
            // would strand an account grouped under it.
            if let Some(bad) = planned
                .iter()
                .find(|r| r.action == chart_plan::Action::Invalid)
            {
                return Err(CommandError::new(
                    "FORBIDDEN",
                    format!(
                        "starter_chart_does_not_fit:{}:{}",
                        bad.number,
                        bad.messages.join(" ")
                    ),
                    "change the account it names, then apply the chart again",
                ));
            }
            let tenant_id = inv.context.tenant_id().to_string();
            let applied = chart_plan::apply(tx, &tenant_id, &planned, &existing).await?;
            let mut result = applied.to_json();
            result["chart"] = key.into();
            result["country"] = country.into();
            result["kept_rows"] = planned
                .iter()
                .filter(|r| r.action == chart_plan::Action::Keep)
                .map(PlannedRow::to_json)
                .collect::<Vec<_>>()
                .into();
            let ids = applied
                .account_ids
                .iter()
                .map(|id| business_id("CHART_OF_ACCOUNTS", id))
                .collect();
            Ok(uow::succeeded(result, ids, vec![]))
        })
    })
    .await
}
