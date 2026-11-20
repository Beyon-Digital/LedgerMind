//! Turnaround arithmetic: reorder suggestions, stock turns, days on hand, order
//! and purchase cycle statistics and stock aging.
//!
//! Everything here is a pure function of exact decimals and whole numbers. The
//! reads (`turnaround_data.rs`) gather the inputs from the movement spine and
//! the order tables and hand them to these functions, so the figures never pass
//! through a binary float and never depend on the journal balances a manual
//! entry could move (requirement 6.4). Ratios are computed with integer
//! arithmetic on the scaled values, so a result is rounded once, half to even,
//! from the exact quotient.

use rust_decimal::Decimal;

/// Why a figure could not be computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnaroundError {
    /// A value was larger than the exact arithmetic can hold.
    Overflow,
    /// An input carried more decimal places than its column allows.
    Scale,
    /// A reorder quantity that is not above zero (the table forbids it).
    InvalidRule,
}

impl TurnaroundError {
    pub fn reason(&self) -> &'static str {
        match self {
            TurnaroundError::Overflow => "turnaround_overflow",
            TurnaroundError::Scale => "turnaround_scale",
            TurnaroundError::InvalidRule => "reorder_rule_invalid",
        }
    }
}

// ---------------------------------------------------------------------------
// Exact scaled integers
// ---------------------------------------------------------------------------

fn pow10(exp: u32) -> Option<i128> {
    10i128.checked_pow(exp)
}

/// `value` as a whole number of `10^-scale` units. Refuses a value with more
/// places than `scale` (it would have to be rounded) or one too large to hold.
fn units(value: &Decimal, scale: u32) -> Result<i128, TurnaroundError> {
    if value.scale() > scale && value.normalize().scale() > scale {
        return Err(TurnaroundError::Scale);
    }
    let normal = value.normalize();
    let own = normal.scale().min(scale);
    let factor = pow10(scale - own).ok_or(TurnaroundError::Overflow)?;
    normal
        .mantissa()
        .checked_mul(factor)
        .ok_or(TurnaroundError::Overflow)
}

/// `numerator / denominator` rounded half to even, both non-negative and the
/// denominator above zero.
fn divide_half_even(numerator: i128, denominator: i128) -> Result<i128, TurnaroundError> {
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let twice = remainder.checked_mul(2).ok_or(TurnaroundError::Overflow)?;
    let round_up = twice > denominator || (twice == denominator && quotient % 2 == 1);
    if round_up {
        quotient.checked_add(1).ok_or(TurnaroundError::Overflow)
    } else {
        Ok(quotient)
    }
}

fn decimal_from_units(value: i128, scale: u32) -> Result<Decimal, TurnaroundError> {
    Decimal::try_from_i128_with_scale(value, scale).map_err(|_| TurnaroundError::Overflow)
}

// ---------------------------------------------------------------------------
// Reorder suggestions (requirement 6.2)
// ---------------------------------------------------------------------------

/// What one reorder rule needs, all in the item's base unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReorderInput {
    pub physical: Decimal,
    pub reserved: Decimal,
    pub on_order: Decimal,
    pub open_demand: Decimal,
    pub reorder_point: Decimal,
    pub reorder_qty: Decimal,
}

/// The projected available quantity and, when it is at or below the reorder
/// point, the quantity to order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reorder {
    pub projected: Decimal,
    pub suggested_qty: Option<Decimal>,
}

/// Physical less reserved, plus what is on order, less the sales demand that
/// holds no reservation.
pub fn projected_available(input: &ReorderInput) -> Result<Decimal, TurnaroundError> {
    input
        .physical
        .checked_sub(input.reserved)
        .and_then(|v| v.checked_add(input.on_order))
        .and_then(|v| v.checked_sub(input.open_demand))
        .ok_or(TurnaroundError::Overflow)
}

/// The suggestion for one rule. When projected available is above the reorder
/// point nothing is suggested. Otherwise it is the smallest whole multiple of
/// the reorder quantity that lifts projected available above the reorder point.
pub fn suggest(input: &ReorderInput) -> Result<Reorder, TurnaroundError> {
    if input.reorder_qty <= Decimal::ZERO {
        return Err(TurnaroundError::InvalidRule);
    }
    let projected = projected_available(input)?;
    if projected > input.reorder_point {
        return Ok(Reorder {
            projected,
            suggested_qty: None,
        });
    }
    let gap = input
        .reorder_point
        .checked_sub(projected)
        .ok_or(TurnaroundError::Overflow)?;
    let qty = input.reorder_qty;
    let multiple = |k: Decimal| k.checked_mul(qty).ok_or(TurnaroundError::Overflow);
    // The division only picks a starting point; the two loops make the result
    // exact whatever rounding the division did.
    let mut k = gap
        .checked_div(qty)
        .ok_or(TurnaroundError::Overflow)?
        .floor()
        .checked_add(Decimal::ONE)
        .ok_or(TurnaroundError::Overflow)?;
    while multiple(k)? <= gap {
        k = k
            .checked_add(Decimal::ONE)
            .ok_or(TurnaroundError::Overflow)?;
    }
    while k > Decimal::ONE && multiple(k - Decimal::ONE)? > gap {
        k -= Decimal::ONE;
    }
    Ok(Reorder {
        projected,
        suggested_qty: Some(multiple(k)?),
    })
}

// ---------------------------------------------------------------------------
// Turns and days on hand (requirement 6.3)
// ---------------------------------------------------------------------------

/// Stock turns: cost of goods sold over the average of opening and closing
/// stock value, to two places. `None` (not enough activity) when nothing was
/// sold or no stock was held, never zero or infinity.
pub fn turns(
    cogs: &Decimal,
    opening_value: &Decimal,
    closing_value: &Decimal,
) -> Result<Option<Decimal>, TurnaroundError> {
    let cogs_units = units(cogs, 4)?;
    let value_sum = units(opening_value, 4)?
        .checked_add(units(closing_value, 4)?)
        .ok_or(TurnaroundError::Overflow)?;
    if cogs_units <= 0 || value_sum <= 0 {
        return Ok(None);
    }
    // cogs / (sum / 2) = 2 * cogs / sum, taken to hundredths.
    let numerator = cogs_units
        .checked_mul(200)
        .ok_or(TurnaroundError::Overflow)?;
    let hundredths = divide_half_even(numerator, value_sum)?;
    decimal_from_units(hundredths, 2).map(Some)
}

/// Days on hand: the days in the range times the average stock value over cost
/// of goods sold, to one place. `None` (not enough activity) when nothing was
/// sold.
pub fn days_on_hand(
    days: u32,
    cogs: &Decimal,
    opening_value: &Decimal,
    closing_value: &Decimal,
) -> Result<Option<Decimal>, TurnaroundError> {
    let cogs_units = units(cogs, 4)?;
    if cogs_units <= 0 || days == 0 {
        return Ok(None);
    }
    let value_sum = units(opening_value, 4)?
        .checked_add(units(closing_value, 4)?)
        .ok_or(TurnaroundError::Overflow)?;
    if value_sum < 0 {
        return Ok(None);
    }
    // days * (sum / 2) / cogs = 5 * days * sum / (10 * cogs), taken to tenths.
    let numerator = value_sum
        .checked_mul(i128::from(days))
        .and_then(|v| v.checked_mul(5))
        .ok_or(TurnaroundError::Overflow)?;
    let tenths = divide_half_even(numerator, cogs_units)?;
    decimal_from_units(tenths, 1).map(Some)
}

// ---------------------------------------------------------------------------
// Order and purchase cycles (requirement 6.3)
// ---------------------------------------------------------------------------

/// Count, average, median and slowest of a set of whole-day durations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleStats {
    pub count: u32,
    /// Mean days, to one place.
    pub average: Decimal,
    /// Median days, to one place (an even count averages the middle two).
    pub median: Decimal,
    pub slowest: u32,
}

/// The statistics of `days`, or `None` when there are none.
pub fn cycle_stats(days: &[u32]) -> Result<Option<CycleStats>, TurnaroundError> {
    if days.is_empty() {
        return Ok(None);
    }
    let count = i128::try_from(days.len()).map_err(|_| TurnaroundError::Overflow)?;
    let total: i128 = days.iter().map(|d| i128::from(*d)).sum();
    let average_tenths = divide_half_even(
        total.checked_mul(10).ok_or(TurnaroundError::Overflow)?,
        count,
    )?;
    let mut sorted = days.to_vec();
    sorted.sort_unstable();
    let middle = sorted.len() / 2;
    let median_tenths = if sorted.len() % 2 == 1 {
        i128::from(sorted[middle]) * 10
    } else {
        (i128::from(sorted[middle - 1]) + i128::from(sorted[middle])) * 5
    };
    Ok(Some(CycleStats {
        count: u32::try_from(days.len()).map_err(|_| TurnaroundError::Overflow)?,
        average: decimal_from_units(average_tenths, 1)?,
        median: decimal_from_units(median_tenths, 1)?,
        slowest: sorted[sorted.len() - 1],
    }))
}

// ---------------------------------------------------------------------------
// Stock aging (requirement 6.3)
// ---------------------------------------------------------------------------

/// The age buckets, by lower bound in days: 0-30, 31-60, 61-90, 91-180 and over
/// 180.
pub const BUCKET_LABELS: [&str; 5] = ["0-30", "31-60", "61-90", "91-180", "over 180"];
const BUCKET_UPPER: [u32; 4] = [30, 60, 90, 180];

/// The bucket an age in whole days falls in.
pub fn bucket_of(age_days: u32) -> usize {
    BUCKET_UPPER
        .iter()
        .position(|upper| age_days <= *upper)
        .unwrap_or(BUCKET_UPPER.len())
}

/// Quantity and value of one stock figure in each age bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aged {
    pub qty: [Decimal; 5],
    pub value: [Decimal; 5],
}

/// Age the on-hand quantity of one item at one warehouse under weighted-average
/// costing: the on-hand quantity is assigned to the most recent receipts first
/// (`receipts` is newest first, each an age in whole days and a quantity), and
/// each receipt's share carries the on-hand value in proportion to its quantity.
/// Values are cut from the running total, so the buckets add up to `on_hand_value`
/// exactly. Any quantity the receipts do not cover (there is none while every
/// unit entered through a movement) is aged as the oldest stock.
pub fn age_buckets(
    on_hand_qty: &Decimal,
    on_hand_value: &Decimal,
    receipts: &[(u32, Decimal)],
) -> Result<Aged, TurnaroundError> {
    const QTY_SCALE: u32 = 8;
    let total_qty = units(on_hand_qty, QTY_SCALE)?;
    let total_value = units(on_hand_value, 4)?;
    let mut qty_units = [0i128; 5];
    let mut remaining = total_qty;
    for (age, qty) in receipts {
        if remaining <= 0 {
            break;
        }
        let take = units(qty, QTY_SCALE)?.min(remaining);
        if take <= 0 {
            continue;
        }
        qty_units[bucket_of(*age)] += take;
        remaining -= take;
    }
    qty_units[4] += remaining.max(0);
    let mut value_units = [0i128; 5];
    if total_qty > 0 {
        let mut running_qty = 0i128;
        let mut cut = 0i128;
        for (bucket, share) in qty_units.iter().enumerate() {
            running_qty += share;
            let numerator = running_qty
                .checked_mul(total_value)
                .ok_or(TurnaroundError::Overflow)?;
            let upto = divide_half_even(numerator, total_qty)?;
            value_units[bucket] = upto - cut;
            cut = upto;
        }
    }
    let mut out = Aged {
        qty: [Decimal::ZERO; 5],
        value: [Decimal::ZERO; 5],
    };
    for bucket in 0..5 {
        out.qty[bucket] = decimal_from_units(qty_units[bucket], QTY_SCALE)?.normalize();
        out.value[bucket] = decimal_from_units(value_units[bucket], 4)?;
    }
    Ok(out)
}
