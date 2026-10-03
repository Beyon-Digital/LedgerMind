//! Allocation drivers — the bounded `FIXED_WEIGHTS` distribution.
//! `spec` = `{"targets":[{"project_id"|"cost_center_id": uuid, "weight":
//! "0.5"}]}` — every run distributes a pool exactly across the targets:
//! `amount_i = pool * weight_i / Σweight` rounded to the 4-dp
//! NUMERIC(28,4) scale with the residual going to the largest-weight
//! target (deterministic, never a float, never leaves a rounding gap).
//! Runs dedupe per (driver, source_ref) — a retried command converges
//! to the same distribution.

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;

use super::digest;
use super::error::ProjectsError;
use super::rows;
use super::rowutil::stmt;
use super::types::*;

const MONEY_SCALE: u32 = 4;

/// `projects.driver.create` — a bounded FIXED_WEIGHTS driver. Targets
/// are validated up front (exists, exactly-one-of project/cost-center,
/// positive weight, weights sum to 1.00000000).
pub async fn create_driver(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &DriverCreateSpec,
) -> Result<AllocationDriver, ProjectsError> {
    let code = spec.code.trim().to_string();
    if code.is_empty() || code.len() > 64 {
        return Err(ProjectsError::forbidden("driver_code_invalid"));
    }
    let name = spec.name.trim().to_string();
    if name.is_empty() || name.len() > 255 {
        return Err(ProjectsError::forbidden("driver_name_invalid"));
    }
    let targets = parse_targets(&spec.spec)?;
    if targets.is_empty() {
        return Err(ProjectsError::forbidden("driver_targets_empty"));
    }
    let mut weight_sum = Decimal::ZERO;
    for t in &targets {
        match (t.project_id, t.cost_center_id) {
            (Some(p), None) => {
                rows::get_project(tx, &ctx.entity_id(), &p)
                    .await?
                    .ok_or_else(|| ProjectsError::not_found("project", p))?;
            }
            (None, Some(c)) => {
                rows::get_cost_center(tx, &ctx.entity_id(), &c)
                    .await?
                    .ok_or_else(|| ProjectsError::not_found("cost_center", c))?;
            }
            _ => return Err(ProjectsError::forbidden("driver_target_xor")),
        }
        weight_sum += t.weight;
    }
    if weight_sum != Decimal::ONE {
        return Err(ProjectsError::forbidden(format!(
            "driver_weights_sum:{}",
            weight_sum
        )));
    }
    let driver = AllocationDriver {
        driver_id: digest::driver_identity(&inv.command_id),
        entity_id: ctx.entity_id(),
        code,
        name,
        kind: AllocationDriverKind::FixedWeights,
        spec: spec.spec.clone(),
        lifecycle: DriverLifecycle::Active,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    rows::insert_driver(tx, &driver).await
}

/// `projects.driver.retire` — ACTIVE → RETIRED.
pub async fn retire_driver(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    _inv: &Invocation,
    driver_id: &uuid::Uuid,
    expected_version: i64,
) -> Result<AllocationDriver, ProjectsError> {
    let driver = rows::get_driver(tx, &ctx.entity_id(), driver_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("driver", driver_id))?;
    if driver.lifecycle != DriverLifecycle::Active {
        return Err(ProjectsError::forbidden(format!(
            "driver_not_active:{}",
            driver.lifecycle.as_str()
        )));
    }
    tx.execute(stmt(
        "UPDATE proj_allocation_drivers SET lifecycle = 'RETIRED', \
         row_version = row_version + 1 \
         WHERE driver_id = $1::uuid AND row_version = $2::bigint",
        vec![driver.driver_id.to_string().into(), expected_version.into()],
    ))
    .await?;
    rows::get_driver(tx, &ctx.entity_id(), driver_id)
        .await?
        .ok_or_else(|| ProjectsError::dependency("driver_reread"))
}

struct Target {
    project_id: Option<uuid::Uuid>,
    cost_center_id: Option<uuid::Uuid>,
    weight: Decimal,
}

fn parse_targets(spec: &serde_json::Value) -> Result<Vec<Target>, ProjectsError> {
    let arr = spec
        .get("targets")
        .and_then(|t| t.as_array())
        .ok_or_else(|| ProjectsError::forbidden("driver_spec_missing_targets"))?;
    let mut out = Vec::with_capacity(arr.len());
    for t in arr {
        let project_id = t
            .get("project_id")
            .and_then(|v| v.as_str())
            .map(uuid::Uuid::parse_str)
            .transpose()
            .map_err(|_| ProjectsError::forbidden("driver_target_uuid"))?;
        let cost_center_id = t
            .get("cost_center_id")
            .and_then(|v| v.as_str())
            .map(uuid::Uuid::parse_str)
            .transpose()
            .map_err(|_| ProjectsError::forbidden("driver_target_uuid"))?;
        let weight = t
            .get("weight")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<Decimal>().ok())
            .ok_or_else(|| ProjectsError::forbidden("driver_target_weight"))?;
        if weight <= Decimal::ZERO {
            return Err(ProjectsError::forbidden("driver_target_weight"));
        }
        out.push(Target {
            project_id,
            cost_center_id,
            weight,
        });
    }
    Ok(out)
}

/// `projects.allocation.run` — distribute `pool_amount` exactly across
/// the driver targets. Deterministic rounding: every line is rounded
/// down to the 4-dp scale and the residual (>= 0) lands on the
/// first-largest-weight target. The run's identity is
/// (driver, source_ref) — re-running with the same ref converges.
pub async fn run(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &AllocationRunSpec,
) -> Result<(Allocation, Vec<AllocationLine>), ProjectsError> {
    let driver = rows::get_driver(tx, &ctx.entity_id(), &spec.driver_id)
        .await?
        .ok_or_else(|| ProjectsError::not_found("driver", spec.driver_id))?;
    if driver.lifecycle != DriverLifecycle::Active {
        return Err(ProjectsError::forbidden(format!(
            "driver_not_active:{}",
            driver.lifecycle.as_str()
        )));
    }
    if spec.pool_amount < Decimal::ZERO {
        return Err(ProjectsError::forbidden("pool_negative"));
    }
    crate::finance::context::CurrencyCode::parse(&spec.currency).map_err(ProjectsError::from)?;
    if spec.source_ref.trim().is_empty() || spec.source_ref.len() > 127 {
        return Err(ProjectsError::forbidden("source_ref_invalid"));
    }
    let allocation = Allocation {
        allocation_id: digest::allocation_identity(&spec.driver_id, &spec.source_ref),
        entity_id: ctx.entity_id(),
        driver_id: spec.driver_id,
        driver_version: driver.row_version,
        pool_amount: spec.pool_amount,
        currency: spec.currency.clone(),
        source_ref: spec.source_ref.trim().to_string(),
        as_of: spec.as_of,
        created_command_id: inv.command_id,
        created_at: None,
    };
    let (row, inserted) = rows::insert_allocation(tx, &allocation).await?;
    if !inserted {
        // Converged: replay the stored lines.
        return Ok((
            row.clone(),
            rows::allocation_lines(tx, &row.allocation_id).await?,
        ));
    }
    let targets = parse_targets(&driver.spec)?;
    let weight_sum: Decimal = targets.iter().map(|t| t.weight).sum();
    if weight_sum != Decimal::ONE {
        return Err(ProjectsError::forbidden("driver_weights_sum"));
    }
    let mut lines = Vec::with_capacity(targets.len());
    let mut distributed = Decimal::ZERO;
    // First pass: floor each share at the money scale.
    let mut shares: Vec<Decimal> = Vec::with_capacity(targets.len());
    for t in &targets {
        let raw = spec.pool_amount * t.weight;
        let floored = raw.round_dp(MONEY_SCALE);
        shares.push(floored);
        distributed += floored;
    }
    // Residual (always >= 0, < line count at 4dp) lands on the largest
    // weight — deterministic largest-remainder.
    let residual = spec.pool_amount - distributed;
    if residual > Decimal::ZERO {
        let (idx, _) = targets
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.weight.cmp(&b.1.weight))
            .ok_or_else(|| ProjectsError::forbidden("driver_targets_empty"))?;
        shares[idx] += residual;
    }
    for (i, (t, amount)) in targets.iter().zip(shares).enumerate() {
        let line = AllocationLine {
            allocation_line_id: digest::allocation_line_identity(&row.allocation_id, i as i32 + 1),
            allocation_id: row.allocation_id,
            seq: i as i32 + 1,
            project_id: t.project_id,
            cost_center_id: t.cost_center_id,
            weight: t.weight,
            amount,
        };
        rows::insert_allocation_line(tx, &ctx.entity_id(), &line).await?;
        lines.push(line);
    }
    Ok((row, lines))
}
