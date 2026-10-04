//! Scenario evaluation — the SEPARATE uncertainty model. A scenario is a
//! declared perturbation set (receipt haircut, payment delay, extra
//! outflows) evaluated deterministically over a base run's recorded
//! inputs. Results persist to `treasury_scenario_evaluations` — never
//! blended into the base projection, always labeled
//! `UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE`, `calibrated = FALSE` (the DDL
//! CHECK enforces both).
//!
//! Rule (handoff §15.3): uncertainty gets its own evaluation — never
//! silently mixed into the deterministic projection, and never named a
//! cash guarantee.

use chrono::{Duration, NaiveDate};
use rust_decimal::Decimal;
use rust_decimal::RoundingStrategy::MidpointNearestEven;
use serde_json::{json, Value};

use crate::render::format_money;

use super::error::TreasuryError;
use super::types::*;

/// The only model kind this lane ships — a declared deterministic
/// overlay, not a calibrated statistical claim.
pub const MODEL_KIND: &str = "SCENARIO_DETERMINISTIC_OVERLAY";

/// The required disclosure string (mirrors the CHECK).
pub const DISCLOSURE: &str = "UNCERTAINTY_ESTIMATE_NOT_A_GUARANTEE";

/// Evaluate `model` over the base run's recorded inputs. Pure function:
/// same manifest + same params → same result.
pub fn evaluate(base_manifest: &Value, model: &ScenarioModel) -> Result<Value, TreasuryError> {
    let as_of = NaiveDate::parse_from_str(
        base_manifest["cutoff"]["accounting_cutoff"]
            .as_str()
            .ok_or_else(|| TreasuryError::dependency("base_manifest_cutoff"))?,
        "%Y-%m-%d",
    )
    .map_err(|_| TreasuryError::dependency("base_manifest_asof"))?;
    let horizon = base_manifest["horizon_weeks"]
        .as_i64()
        .unwrap_or(super::projection::HORIZON_WEEKS as i64) as i32;
    let functional = base_manifest["functional_currency"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let opening: Decimal = base_manifest["opening"]["confirmed"]
        .as_str()
        .ok_or_else(|| TreasuryError::dependency("base_manifest_opening"))?
        .parse()
        .map_err(|_| TreasuryError::dependency("base_manifest_opening_decode"))?;

    // Rebuild the base flow set from the manifest, then perturb:
    //   haircut  — expected INFLOWS scale by (100 − pct)/100 (receipts
    //              arrive lighter than booked)
    //   delay    — expected OUTFLOWS shift N weeks later (payments are
    //              deferred — receipts are not a payment)
    //   extra    — additional expected outflows in named weeks
    let mut flows: Vec<Flow> = Vec::new();
    for it in base_manifest["inputs"]
        .as_array()
        .ok_or_else(|| TreasuryError::dependency("base_manifest_inputs"))?
    {
        let state = match it["state"].as_str().unwrap_or("") {
            "SCHEDULED_IN" => FlowState::ScheduledIn,
            "SCHEDULED_OUT" => FlowState::ScheduledOut,
            "EXPECTED_IN" => FlowState::ExpectedIn,
            "EXPECTED_OUT" => FlowState::ExpectedOut,
            _ => continue,
        };
        let mut date = NaiveDate::parse_from_str(
            it["date"].as_str().unwrap_or_default(),
            "%Y-%m-%d",
        )
        .map_err(|_| TreasuryError::dependency("base_manifest_date"))?;
        let mut functional_amt: Option<Decimal> =
            it["functional"].as_str().and_then(|s| s.parse().ok());
        if state == FlowState::ExpectedIn {
            if let Some(f) = functional_amt {
                functional_amt = Some(
                    (f * (Decimal::from(100) - model.receipt_haircut_percent)
                        / Decimal::from(100))
                    .round_dp_with_strategy(4, MidpointNearestEven),
                );
            }
        } else if state == FlowState::ExpectedOut {
            date += Duration::days(7 * model.payment_delay_weeks as i64);
        }
        flows.push(Flow {
            source_kind: it["src"].as_str().unwrap_or("").to_string(),
            source_id: it["id"].as_str().unwrap_or("").to_string(),
            date,
            overdue: date < as_of,
            state,
            amount: it["amount"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or(Decimal::ZERO),
            currency: it["currency"].as_str().unwrap_or("").to_string(),
            functional: functional_amt,
            fx: it["fx"].as_object().cloned().map(Value::Object),
        });
    }
    for ex in &model.extra_outflows {
        flows.push(Flow {
            source_kind: "SCENARIO_EXTRA_OUTFLOW".into(),
            source_id: ex.note.clone(),
            date: as_of + Duration::days(7 * ex.week_index as i64),
            overdue: false,
            state: FlowState::ExpectedOut,
            amount: ex.amount,
            currency: functional.clone(),
            functional: Some(ex.amount),
            fx: None,
        });
    }

    let lines = super::projection::project(as_of, horizon, &functional, opening, &flows);
    let mut weeks = Vec::new();
    for w in 0..horizon {
        let get = |m: &str| -> Decimal {
            lines
                .iter()
                .find(|l| l.week_index == w && l.measure == m)
                .map(|l| l.amount)
                .unwrap_or(Decimal::ZERO)
        };
        let min_floor = get("FLOOR_CLOSE");
        // Extra outflows are tracked separately from the organic
        // EXPECTED_OUT fold — the perturbation stays visible.
        let extra_out: Decimal = flows
            .iter()
            .filter(|f| f.source_kind == "SCENARIO_EXTRA_OUTFLOW")
            .filter(|f| {
                super::projection::week_index(as_of, f.date, horizon) == Some(w)
            })
            .filter_map(|f| f.functional)
            .sum();
        let bucket_start = lines
            .iter()
            .find(|l| l.week_index == w)
            .map(|l| l.week_start)
            .unwrap_or(as_of);
        weeks.push(json!({
            "week_index": w,
            "week_start": bucket_start.to_string(),
            "scheduled_in": format_money(&get("SCHEDULED_IN")),
            "scheduled_out": format_money(&(-get("SCHEDULED_OUT"))),
            "expected_in": format_money(&get("EXPECTED_IN")),
            "expected_out": format_money(&(-get("EXPECTED_OUT"))),
            "extra_out": format_money(&extra_out),
            "floor_close": format_money(&min_floor),
            "projected_close": format_money(&get("PROJECTED_CLOSE")),
            "disclosure": DISCLOSURE,
            "calibrated": false,
        }));
    }
    let min_floor = weeks
        .iter()
        .filter_map(|w| w["floor_close"].as_str().and_then(|s| s.parse::<Decimal>().ok()))
        .min()
        .unwrap_or(Decimal::ZERO);
    Ok(json!({
        "weeks": weeks,
        "min_floor_close": format_money(&min_floor),
        "disclosure": DISCLOSURE,
        "calibrated": false,
        "guarantee_claim": "NONE",
        "model_kind": MODEL_KIND,
    }))
}
