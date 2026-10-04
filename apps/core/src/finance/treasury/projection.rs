//! The deterministic 13-week projection — a pure fold over collected
//! source flows. No model magic: identical input state produces identical
//! lines and an identical `projection_digest`, and the persisted manifest
//! carries enough recorded input for [`replay_projection`] to prove it.
//!
//! Measure semantics (the separation the lane exists to hold):
//! - `OPEN_CONFIRMED` — week-0 confirmed opening (balance − restricted).
//! - `SCHEDULED_IN`/`SCHEDULED_OUT` — approved commitments only.
//! - `EXPECTED_IN`/`EXPECTED_OUT` — expected flows, never available funds.
//! - `OVERDUE_IN` — the overdue subset of expected inflows (week 0 only).
//! - `FLOOR_CLOSE` — confirmed + scheduled only: the floor a spending
//!   decision may stand on.
//! - `PROJECTED_CLOSE` — floor + expected: a projection, never funds.
//!
//! Outflow measures store NEGATIVE amounts so `open + Σ measures` is the
//! running close with ordinary addition.

use chrono::{Datelike, Duration, NaiveDate};
use rust_decimal::Decimal;
use serde_json::{json, Value};

use crate::render::format_money;

use super::digest;
use super::error::TreasuryError;
use super::types::*;

/// Weeks in the deterministic horizon.
pub const HORIZON_WEEKS: i32 = 13;

/// The Monday of `date`'s ISO (Mon–Sun) calendar week.
fn monday_of(date: NaiveDate) -> NaiveDate {
    date - Duration::days(date.weekday().num_days_from_monday() as i64)
}

/// Week bucket for a flow date: `None` when it lands outside the horizon.
///
/// Buckets are ISO calendar weeks. Week 0 is the current position —
/// today plus every overdue flow (date <= as_of). For dates after
/// as_of, the bucket is the ISO-week offset from as_of's week, except
/// the remainder of the current week (offset 0), which merges into
/// week 1 together with the next calendar week — "week 1" is the
/// coming week plus whatever is left of this one.
pub fn week_index(as_of: NaiveDate, date: NaiveDate, horizon_weeks: i32) -> Option<i32> {
    if date <= as_of {
        return Some(0);
    }
    let iso_offset = (monday_of(date) - monday_of(as_of)).num_weeks() as i32;
    let w = iso_offset.max(1);
    (w < horizon_weeks).then_some(w)
}

/// Inclusive [start, end] coverage of one week bucket.
fn week_range(as_of: NaiveDate, w: i32) -> (NaiveDate, NaiveDate) {
    if w == 0 {
        // The position bucket is a point — today and overdue.
        return (as_of, as_of);
    }
    if w == 1 {
        // Remainder of the current week + the next full ISO week.
        return (
            as_of + Duration::days(1),
            monday_of(as_of) + Duration::days(13),
        );
    }
    let start = monday_of(as_of) + Duration::days(7 * w as i64);
    (start, start + Duration::days(6))
}

/// Fold collected flows into the 13-week line set — pure Decimal math.
pub fn project(
    as_of: NaiveDate,
    horizon_weeks: i32,
    functional_currency: &str,
    opening_confirmed: Decimal,
    flows: &[Flow],
) -> Vec<ProjectionLine> {
    let mut lines = Vec::new();
    lines.push(ProjectionLine {
        week_index: 0,
        week_start: as_of,
        week_end: as_of,
        measure: "OPEN_CONFIRMED",
        amount: opening_confirmed,
        currency: functional_currency.to_string(),
        source_count: 0,
        detail: json!({"basis": "book_balance_minus_declared_restricted"}),
    });

    let mut floor = opening_confirmed;
    let mut expected_cum = Decimal::ZERO;
    for w in 0..horizon_weeks {
        let (week_start, week_end) = week_range(as_of, w);
        let bucket: Vec<&Flow> = flows
            .iter()
            .filter(|f| week_index(as_of, f.date, horizon_weeks) == Some(w))
            .collect();

        let sum = |state: FlowState| -> (Decimal, i64, Vec<Value>) {
            let mut total = Decimal::ZERO;
            let mut count = 0i64;
            let mut detail = Vec::new();
            for f in bucket.iter().filter(|f| f.state == state) {
                let amt = f.functional.unwrap_or(Decimal::ZERO);
                total += amt;
                count += 1;
                if detail.len() < 64 {
                    detail.push(json!({
                        "source_kind": f.source_kind,
                        "source_id": f.source_id,
                        "date": f.date.to_string(),
                        "amount": format_money(&f.amount),
                        "currency": f.currency,
                        "functional": f.functional.map(|v| format_money(&v)),
                        "unconverted": f.functional.is_none(),
                        "overdue": f.overdue,
                    }));
                }
            }
            (total, count, detail)
        };

        let (sin, sin_n, sin_d) = sum(FlowState::ScheduledIn);
        let (sout, sout_n, sout_d) = sum(FlowState::ScheduledOut);
        let (ein, ein_n, ein_d) = sum(FlowState::ExpectedIn);
        let (eout, eout_n, eout_d) = sum(FlowState::ExpectedOut);
        let overdue_count = bucket
            .iter()
            .filter(|f| f.overdue && f.state == FlowState::ExpectedIn)
            .count() as i64;
        let overdue_amount: Decimal = bucket
            .iter()
            .filter(|f| f.overdue && f.state == FlowState::ExpectedIn)
            .filter_map(|f| f.functional)
            .sum();

        floor += sin - sout;
        expected_cum += ein - eout;
        lines.push(ProjectionLine {
            week_index: w,
            week_start,
            week_end,
            measure: "SCHEDULED_IN",
            amount: sin,
            currency: functional_currency.to_string(),
            source_count: sin_n,
            detail: json!({"flows": sin_d}),
        });
        lines.push(ProjectionLine {
            week_index: w,
            week_start,
            week_end,
            measure: "SCHEDULED_OUT",
            amount: -sout,
            currency: functional_currency.to_string(),
            source_count: sout_n,
            detail: json!({"flows": sout_d}),
        });
        lines.push(ProjectionLine {
            week_index: w,
            week_start,
            week_end,
            measure: "EXPECTED_IN",
            amount: ein,
            currency: functional_currency.to_string(),
            source_count: ein_n,
            detail: if w == 0 {
                json!({"flows": ein_d, "overdue_amount": format_money(&overdue_amount),
                       "overdue_count": overdue_count})
            } else {
                json!({"flows": ein_d})
            },
        });
        lines.push(ProjectionLine {
            week_index: w,
            week_start,
            week_end,
            measure: "EXPECTED_OUT",
            amount: -eout,
            currency: functional_currency.to_string(),
            source_count: eout_n,
            detail: json!({"flows": eout_d}),
        });
        // The overdue subset is a derived view of week-0 EXPECTED_IN —
        // computed for result/digest purposes, persisted in that row's
        // detail, never as its own stored measure.
        if w == 0 {
            lines.push(ProjectionLine {
                week_index: 0,
                week_start,
                week_end,
                measure: "OVERDUE_IN",
                amount: overdue_amount,
                currency: functional_currency.to_string(),
                source_count: overdue_count,
                detail: json!({"subset_of": "EXPECTED_IN"}),
            });
        }
        lines.push(ProjectionLine {
            week_index: w,
            week_start,
            week_end,
            measure: "FLOOR_CLOSE",
            amount: floor,
            currency: functional_currency.to_string(),
            source_count: 0,
            detail: json!({"basis": "confirmed_plus_scheduled"}),
        });
        lines.push(ProjectionLine {
            week_index: w,
            week_start,
            week_end,
            measure: "PROJECTED_CLOSE",
            amount: floor + expected_cum,
            currency: functional_currency.to_string(),
            source_count: 0,
            detail: json!({"basis": "floor_plus_expected_cumulative", "guarantee": "NONE"}),
        });
    }
    lines
}

/// Canonical JSON rendering of a line set — the digest input.
pub fn lines_json(lines: &[ProjectionLine]) -> Value {
    Value::Array(
        lines
            .iter()
            .map(|l| {
                json!({
                    "week_index": l.week_index,
                    "week_start": l.week_start.to_string(),
                    "week_end": l.week_end.to_string(),
                    "measure": l.measure,
                    "amount": format_money(&l.amount),
                    "currency": l.currency,
                    "source_count": l.source_count,
                    "detail": l.detail,
                })
            })
            .collect(),
    )
}

/// Canonical input manifest rows — one per collected flow + per opening
/// account; ids/dates/amounts/currencies/fx only (no wall-clock).
pub fn input_items_json(items: &[Value]) -> String {
    crate::finance::commands::digest::canonical_json(&Value::Array(items.to_vec()))
}

/// The canonical manifest of a forecast result/run row — the value
/// `replay_projection` consumes. Kept as an explicit extract so callers
/// never hand a raw receipt to the replay by accident.
pub fn manifest_of(manifest: &Value) -> Value {
    manifest.clone()
}

/// Recompute `projection_digest` from a stored manifest — the replay
/// proof that the projection is a pure function of recorded inputs.
pub fn replay_projection(manifest: &Value) -> Result<String, TreasuryError> {
    let opening: Decimal = manifest["opening"]["confirmed"]
        .as_str()
        .ok_or_else(|| TreasuryError::dependency("manifest_opening_missing"))?
        .parse()
        .map_err(|_| TreasuryError::dependency("manifest_opening_decode"))?;
    let as_of = NaiveDate::parse_from_str(
        manifest["cutoff"]["accounting_cutoff"]
            .as_str()
            .ok_or_else(|| TreasuryError::dependency("manifest_cutoff_missing"))?,
        "%Y-%m-%d",
    )
    .map_err(|_| TreasuryError::dependency("manifest_asof_decode"))?;
    let horizon = manifest["horizon_weeks"]
        .as_i64()
        .unwrap_or(HORIZON_WEEKS as i64) as i32;
    let functional = manifest["functional_currency"]
        .as_str()
        .unwrap_or("")
        .to_string();

    let mut flows = Vec::new();
    for it in manifest["inputs"]
        .as_array()
        .ok_or_else(|| TreasuryError::dependency("manifest_inputs_missing"))?
    {
        let state = match it["state"].as_str().unwrap_or("") {
            "SCHEDULED_IN" => FlowState::ScheduledIn,
            "SCHEDULED_OUT" => FlowState::ScheduledOut,
            "EXPECTED_IN" => FlowState::ExpectedIn,
            "EXPECTED_OUT" => FlowState::ExpectedOut,
            other => {
                return Err(TreasuryError::dependency(format!(
                    "manifest_input_state:{other}"
                )))
            }
        };
        let date = NaiveDate::parse_from_str(
            it["date"]
                .as_str()
                .ok_or_else(|| TreasuryError::dependency("manifest_input_date_missing"))?,
            "%Y-%m-%d",
        )
        .map_err(|_| TreasuryError::dependency("manifest_input_date_decode"))?;
        flows.push(Flow {
            source_kind: it["src"].as_str().unwrap_or("").to_string(),
            source_id: it["id"].as_str().unwrap_or("").to_string(),
            date,
            overdue: it["overdue"].as_bool().unwrap_or(false),
            state,
            amount: it["amount"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or(Decimal::ZERO),
            currency: it["currency"].as_str().unwrap_or("").to_string(),
            functional: it["functional"].as_str().and_then(|s| s.parse().ok()),
            fx: it["fx"].as_object().cloned().map(Value::Object),
        });
    }

    let lines = project(as_of, horizon, &functional, opening, &flows);
    Ok(digest::projection_digest(&lines_json(&lines)))
}
