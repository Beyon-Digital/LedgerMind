//! The bounded straight-line schedule engine — pure functions, no I/O.
//!
//! `STRAIGHT_LINE_MONTHLY` spreads an obligation's schedule amount over
//! its fixed service window by calendar-month coverage periods, prorated
//! on exact days. Rounding is deterministic: every period amount is
//! `round4(amount × days / total_days)` and the residual lands on the
//! LAST period — so Σ occurrences always equals the schedule amount
//! exactly, which is what makes the reconciliation identity hold.

use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;

use super::error::RevenueError;

/// The first day of the month after `d`'s month.
fn first_of_next_month(d: NaiveDate) -> NaiveDate {
    if d.month() == 12 {
        NaiveDate::from_ymd_opt(d.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(d.year(), d.month() + 1, 1)
    }
    .expect("month rollover")
}

/// Split `[start, end)` into calendar-aligned coverage periods: a leading
/// partial month, whole calendar months, and a trailing partial month.
/// Empty when `start >= end`.
pub fn month_periods(start: NaiveDate, end: NaiveDate) -> Vec<(NaiveDate, NaiveDate)> {
    let mut out = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let boundary = first_of_next_month(cursor);
        let period_end = if boundary < end { boundary } else { end };
        out.push((cursor, period_end));
        cursor = period_end;
    }
    out
}

/// Days covered by `[start, end)` — `end` exclusive.
fn coverage_days(start: NaiveDate, end: NaiveDate) -> i64 {
    (end - start).num_days()
}

/// One materialized occurrence before ids are attached.
#[derive(Debug, Clone)]
pub struct OccurrencePart {
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    /// The accounting date the occurrence should post under — the last
    /// covered day of its period.
    pub recognition_date: NaiveDate,
    pub amount: Decimal,
}

/// Spread `total` over `[coverage_start, coverage_end)` by monthly
/// day-proration. Deterministic: the final period absorbs the rounding
/// residual so the parts sum to `total` exactly.
pub fn spread_monthly(
    total: Decimal,
    coverage_start: NaiveDate,
    coverage_end: NaiveDate,
) -> Result<Vec<OccurrencePart>, RevenueError> {
    if total <= Decimal::ZERO {
        return Ok(vec![]);
    }
    let periods = month_periods(coverage_start, coverage_end);
    if periods.is_empty() {
        return Err(RevenueError::forbidden(format!(
            "schedule_window_elapsed:{coverage_start}..{coverage_end}"
        )));
    }
    let total_days = coverage_days(coverage_start, coverage_end);
    let mut out = Vec::with_capacity(periods.len());
    let mut allocated = Decimal::ZERO;
    let last = periods.len() - 1;
    for (i, (ps, pe)) in periods.iter().enumerate() {
        let amount = if i == last {
            total - allocated
        } else {
            let a = (total * Decimal::from(coverage_days(*ps, *pe)) / Decimal::from(total_days))
                .round_dp(4);
            allocated += a;
            a
        };
        let recognition_date = *pe - chrono::Duration::days(1);
        out.push(OccurrencePart {
            period_start: *ps,
            period_end: *pe,
            recognition_date,
            amount,
        });
    }
    Ok(out)
}

/// Prorate `pool` across `weights` — deterministic largest-order split
/// with the residual landing on the last positive-weight entry. Returns
/// per-index shares summing to `pool` exactly. All-zero weights with a
/// non-zero pool is a caller bug, refused.
pub fn prorate(pool: Decimal, weights: &[Decimal]) -> Result<Vec<Decimal>, RevenueError> {
    let total_w: Decimal = weights.iter().copied().sum();
    if pool <= Decimal::ZERO {
        return Ok(vec![Decimal::ZERO; weights.len()]);
    }
    if total_w <= Decimal::ZERO {
        return Err(RevenueError::forbidden("allocation_weights_empty"));
    }
    let mut shares = vec![Decimal::ZERO; weights.len()];
    let mut allocated = Decimal::ZERO;
    let last_positive = weights.iter().rposition(|w| *w > Decimal::ZERO);
    for (i, w) in weights.iter().enumerate() {
        if Some(i) == last_positive {
            shares[i] = pool - allocated;
        } else if *w > Decimal::ZERO {
            let share = (pool * *w / total_w).round_dp(4);
            shares[i] = share;
            allocated += share;
        }
    }
    Ok(shares)
}

/// The elapsed fraction of `[start, end)` as of `as_of`, clamped to
/// `[0, 1]` — the cumulative-catchup target ratio.
pub fn elapsed_fraction(start: NaiveDate, end: NaiveDate, as_of: NaiveDate) -> Decimal {
    let total = coverage_days(start, end);
    if total <= 0 {
        return Decimal::ONE;
    }
    let elapsed = coverage_days(start, if as_of < end { as_of } else { end });
    if elapsed <= 0 {
        return Decimal::ZERO;
    }
    Decimal::from(elapsed) / Decimal::from(total)
}
