//! Property tests for the pure turnaround arithmetic (roadmap Phase 6, slice S10,
//! `.kiro/specs/inventory-orders/`): reorder suggestions (Property 12) and the
//! turnaround measures (Property 14). No database is involved. Every property is
//! checked against an independent exact computation on whole scaled integers, and
//! the source of the arithmetic is scanned for binary floating point.

use core_lib::finance::inventory::turnaround::{
    age_buckets, bucket_of, cycle_stats, days_on_hand, suggest, turns, Reorder, ReorderInput,
};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use rust_decimal::Decimal;

/// A quantity at a generated scale: `mantissa` with `scale` places.
fn at_scale(mantissa: i64, scale: u32) -> Decimal {
    Decimal::new(mantissa, scale)
}

/// `value` as whole units of 10^-16, the finest scale the inputs carry.
fn sixteen(value: &Decimal) -> i128 {
    let normal = value.normalize();
    normal.mantissa() * 10i128.pow(16 - normal.scale())
}

fn four(value: &Decimal) -> i128 {
    let normal = value.normalize();
    assert!(normal.scale() <= 4, "money has at most four places");
    normal.mantissa() * 10i128.pow(4 - normal.scale())
}

fn eight(value: &Decimal) -> i128 {
    let normal = value.normalize();
    assert!(normal.scale() <= 8, "quantity has at most eight places");
    normal.mantissa() * 10i128.pow(8 - normal.scale())
}

fn runner() -> TestRunner {
    TestRunner::new(Config {
        cases: 300,
        failure_persistence: None,
        ..Config::default()
    })
}

// ---------------------------------------------------------------------------
// Property 12: reorder arithmetic
// ---------------------------------------------------------------------------

type Quantity = (i64, u32);

fn quantity() -> impl Strategy<Value = Quantity> {
    (0i64..=2_000_000_000_000, 0u32..=8)
}

/// Property 12: Reorder arithmetic.
///
/// For generated stock, reservations, on-order and unreserved demand quantities
/// (the on-order figure carrying up to sixteen places, as a purchase quantity
/// converted to the base unit does), projected available equals physical less
/// reserved plus on order less demand, exactly. At or below the reorder point the
/// suggestion is the smallest whole multiple of the reorder quantity that lifts
/// projected available above the reorder point; above it there is none.
///
/// **Validates: Requirement 6.2**
#[test]
fn property_12_reorder_arithmetic() {
    let strategy = (
        quantity(),
        quantity(),
        (0i64..=2_000_000_000_000, 0u32..=16),
        quantity(),
        quantity(),
        (1i64..=2_000_000_000, 0u32..=8),
        0u8..5,
        1i64..=4,
    );
    runner()
        .run(
            &strategy,
            |(physical, reserved, on_order, demand, point, qty, mode, multiple)| {
                // Mode 0 draws the reorder point freely. The others place it on a
                // boundary of the projected quantity, where the rule changes: at it,
                // a whole number of reorder quantities above it, and one unit either
                // side of it (a purchase quantity with sixteen places cannot make a
                // reorder point of eight, so those modes keep the on-order figure at
                // eight).
                let on_order = if mode == 0 {
                    on_order
                } else {
                    (on_order.0, on_order.1.min(8))
                };
                let reorder_qty = at_scale(qty.0, qty.1);
                let projected_now = at_scale(physical.0, physical.1)
                    - at_scale(reserved.0, reserved.1)
                    + at_scale(on_order.0, on_order.1)
                    - at_scale(demand.0, demand.1);
                let reorder_point = match mode {
                    0 => at_scale(point.0, point.1),
                    1 => projected_now,
                    2 => projected_now + reorder_qty * Decimal::from(multiple),
                    3 => projected_now - Decimal::new(1, 8),
                    _ => projected_now + Decimal::new(1, 8),
                };
                let reorder_point = if reorder_point.is_sign_negative() {
                    Decimal::ZERO
                } else {
                    reorder_point
                };
                let input = ReorderInput {
                    physical: at_scale(physical.0, physical.1),
                    reserved: at_scale(reserved.0, reserved.1),
                    on_order: at_scale(on_order.0, on_order.1),
                    open_demand: at_scale(demand.0, demand.1),
                    reorder_point,
                    reorder_qty,
                };
                let expected = sixteen(&input.physical) - sixteen(&input.reserved)
                    + sixteen(&input.on_order)
                    - sixteen(&input.open_demand);
                let point_units = sixteen(&input.reorder_point);
                let qty_units = sixteen(&input.reorder_qty);
                let Reorder {
                    projected,
                    suggested_qty,
                } = suggest(&input).expect("inputs are within range");
                prop_assert_eq!(sixteen(&projected), expected);
                match suggested_qty {
                    None => prop_assert!(expected > point_units),
                    Some(s) => {
                        prop_assert!(expected <= point_units);
                        let s_units = sixteen(&s);
                        prop_assert!(s_units > 0);
                        // A whole multiple of the reorder quantity.
                        prop_assert_eq!(s_units % qty_units, 0);
                        // It lifts projected above the point ...
                        prop_assert!(expected + s_units > point_units);
                        // ... and one multiple fewer would not.
                        prop_assert!(expected + s_units - qty_units <= point_units);
                    }
                }
                Ok(())
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_reorder_quantity_of_zero_is_refused() {
    let input = ReorderInput {
        physical: Decimal::ONE,
        reserved: Decimal::ZERO,
        on_order: Decimal::ZERO,
        open_demand: Decimal::ZERO,
        reorder_point: Decimal::TEN,
        reorder_qty: Decimal::ZERO,
    };
    assert!(suggest(&input).is_err());
}

#[test]
fn the_suggestion_at_the_point_is_one_multiple() {
    // Projected 5 with a point of 5 is "at" the point: one multiple of 4 lifts it
    // to 9, above 5.
    let input = ReorderInput {
        physical: Decimal::new(5, 0),
        reserved: Decimal::ZERO,
        on_order: Decimal::ZERO,
        open_demand: Decimal::ZERO,
        reorder_point: Decimal::new(5, 0),
        reorder_qty: Decimal::new(4, 0),
    };
    assert_eq!(
        suggest(&input).unwrap().suggested_qty,
        Some(Decimal::new(4, 0))
    );
}

// ---------------------------------------------------------------------------
// Property 14: turnaround measures
// ---------------------------------------------------------------------------

/// Exact `numerator / denominator` rounded half to even, by the other route:
/// compare the remainder with half the denominator after the integer quotient.
fn half_even(numerator: i128, denominator: i128) -> i128 {
    let q = numerator.div_euclid(denominator);
    let r2 = 2 * numerator.rem_euclid(denominator);
    if r2 > denominator || (r2 == denominator && q % 2 != 0) {
        q + 1
    } else {
        q
    }
}

fn expected_assignment(on_hand: i128, receipts: &[(u32, Decimal)]) -> [i128; 5] {
    let mut out = [0i128; 5];
    let mut left = on_hand;
    for (age, qty) in receipts {
        let take = eight(qty).min(left);
        left -= take;
        out[bucket_of(*age)] += take;
        if left == 0 {
            break;
        }
    }
    out[4] += left;
    out
}

/// Property 14: Turnaround measures.
///
/// Stock turns are cost of goods sold over the average of opening and closing
/// stock value, to two places; days on hand are the days in the range times that
/// average over cost of goods sold, to one place; both are rounded once, half to
/// even, from the exact quotient, and read as "not enough activity" (`None`)
/// when there is no cost of goods sold, never zero or infinity. The order and
/// purchase cycle statistics are the count, the mean, the median and the slowest
/// of the days. The on-hand stock aged into buckets keeps every unit and every
/// cent: the buckets add up to the on-hand quantity and value exactly, newer
/// receipts take quantity first, and a bucket's value is its share of the total
/// to within one hundredth of a cent.
///
/// **Validates: Requirements 6.3, 6.4**
#[test]
fn property_14_turnaround_measures() {
    let strategy = (
        // cogs, opening and closing value in hundredths of a cent (four places)
        (
            0i64..=40_000_000_000,
            0i64..=40_000_000_000,
            0i64..=40_000_000_000,
        ),
        1u32..=3660,
        proptest::collection::vec(0u32..=400, 0..60),
        // on-hand quantity units, value, and receipts (age, quantity units)
        (
            1i64..=5_000_000_000,
            0i64..=40_000_000_000,
            proptest::collection::vec((1i64..=2_000_000_000, 0u32..=20), 1..8),
        ),
    );
    runner()
        .run(
            &strategy,
            |((cogs, opening, closing), days, cycle, aging)| {
                let cogs_d = at_scale(cogs, 4);
                let opening_d = at_scale(opening, 4);
                let closing_d = at_scale(closing, 4);

                // Turns.
                let sum = i128::from(opening) + i128::from(closing);
                let turned = turns(&cogs_d, &opening_d, &closing_d).unwrap();
                if cogs == 0 || sum == 0 {
                    prop_assert_eq!(turned, None);
                } else {
                    let t = turned.expect("there is activity");
                    prop_assert_eq!(t.scale(), 2);
                    prop_assert_eq!(t.mantissa(), half_even(200 * i128::from(cogs), sum));
                }

                // Days on hand.
                let held = days_on_hand(days, &cogs_d, &opening_d, &closing_d).unwrap();
                if cogs == 0 {
                    prop_assert_eq!(held, None);
                } else {
                    let d = held.expect("there is activity");
                    prop_assert_eq!(d.scale(), 1);
                    prop_assert_eq!(
                        d.mantissa(),
                        half_even(5 * i128::from(days) * sum, i128::from(cogs))
                    );
                }

                // Cycle statistics.
                match cycle_stats(&cycle).unwrap() {
                    None => prop_assert!(cycle.is_empty()),
                    Some(stats) => {
                        let n = cycle.len() as i128;
                        let total: i128 = cycle.iter().map(|d| i128::from(*d)).sum();
                        prop_assert_eq!(i128::from(stats.count), n);
                        prop_assert_eq!(stats.slowest, *cycle.iter().max().unwrap());
                        prop_assert_eq!(stats.average.mantissa(), half_even(10 * total, n));
                        // The median splits the days: no more than half are below it
                        // and no more than half are above it.
                        let median_tenths = stats.median.mantissa();
                        let below = cycle
                            .iter()
                            .filter(|d| i128::from(**d) * 10 < median_tenths)
                            .count() as i128;
                        let above = cycle
                            .iter()
                            .filter(|d| i128::from(**d) * 10 > median_tenths)
                            .count() as i128;
                        prop_assert!(2 * below <= n && 2 * above <= n);
                        // And it is a value or the midpoint of two neighbouring values.
                        let mut sorted = cycle.clone();
                        sorted.sort_unstable();
                        let low = sorted[(cycle.len() - 1) / 2];
                        let high = sorted[cycle.len() / 2];
                        prop_assert_eq!(median_tenths, (i128::from(low) + i128::from(high)) * 5);
                    }
                }

                // Aging.
                let (on_hand_units, value, raw_receipts) = aging;
                let on_hand = at_scale(on_hand_units, 8);
                let value_d = at_scale(value, 4);
                let mut age = 0u32;
                let mut receipts = Vec::new();
                let mut covered = 0i128;
                for (qty, step) in raw_receipts {
                    age += step * 10;
                    receipts.push((age, at_scale(qty, 8)));
                    covered += i128::from(qty);
                }
                // The receipts always cover what is on hand, as the movements do.
                if covered < i128::from(on_hand_units) {
                    receipts.push((age + 1, at_scale(on_hand_units - covered as i64, 8)));
                }
                let aged = age_buckets(&on_hand, &value_d, &receipts).unwrap();
                let want = expected_assignment(i128::from(on_hand_units), &receipts);
                let qty_total: i128 = aged.qty.iter().map(eight).sum();
                let value_total: i128 = aged.value.iter().map(four).sum();
                prop_assert_eq!(qty_total, i128::from(on_hand_units));
                prop_assert_eq!(value_total, i128::from(value));
                for (bucket, wanted) in want.iter().enumerate() {
                    prop_assert_eq!(eight(&aged.qty[bucket]), *wanted);
                    let v = four(&aged.value[bucket]);
                    prop_assert!(v >= 0);
                    // value / total value = quantity / total quantity, to one unit.
                    let lhs = v * i128::from(on_hand_units);
                    let rhs = *wanted * i128::from(value);
                    prop_assert!(
                        (lhs - rhs).abs() <= i128::from(on_hand_units),
                        "bucket {} carries {} of {}",
                        bucket,
                        v,
                        value
                    );
                }
                Ok(())
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn no_cost_of_goods_sold_is_not_enough_activity() {
    let zero = Decimal::ZERO;
    let stock = Decimal::new(1_000_000, 4);
    assert_eq!(turns(&zero, &stock, &stock).unwrap(), None);
    assert_eq!(days_on_hand(30, &zero, &stock, &stock).unwrap(), None);
    // Sold, but no stock was ever held: turns cannot be stated, and days on hand
    // is a true zero.
    let sold = Decimal::new(500_000, 4);
    assert_eq!(turns(&sold, &zero, &zero).unwrap(), None);
    assert_eq!(
        days_on_hand(30, &sold, &zero, &zero).unwrap(),
        Some(Decimal::new(0, 1))
    );
}

/// A quotient that lands exactly between two results goes to the even digit, the
/// rule money uses everywhere (half to even, never half up).
#[test]
fn rounding_ties_go_to_the_even_digit() {
    let units = |n: i64| Decimal::new(n, 4);
    // Turns: 200 x cogs / (opening + closing) in hundredths. Stock of 400 units
    // between the two ends puts cogs of 1, 3, 5 and 7 units on 0.5, 1.5, 2.5, 3.5.
    for (cogs, hundredths) in [(1, 0), (3, 2), (5, 2), (7, 4)] {
        let turned = turns(&units(cogs), &units(150), &units(250))
            .unwrap()
            .unwrap();
        assert_eq!(turned, Decimal::new(hundredths, 2), "cogs of {cogs} units");
    }
    // Days on hand: 5 x days x (opening + closing) / cogs in tenths.
    for (sum, cogs, tenths) in [(1, 2, 2), (3, 2, 8), (5, 2, 12), (7, 2, 18)] {
        let held = days_on_hand(1, &units(cogs), &units(sum), &units(0))
            .unwrap()
            .unwrap();
        assert_eq!(held, Decimal::new(tenths, 1), "stock of {sum} units");
    }
    // The mean of the days: 16 days adding to 4 are 0.25 on average, and adding to
    // 12 are 0.75.
    let mut few = vec![0u32; 12];
    few.extend([1, 1, 1, 1]);
    assert_eq!(
        cycle_stats(&few).unwrap().unwrap().average,
        Decimal::new(2, 1)
    );
    let mut more = vec![0u32; 12];
    more.extend([3, 3, 3, 3]);
    assert_eq!(
        cycle_stats(&more).unwrap().unwrap().average,
        Decimal::new(8, 1)
    );
}

#[test]
fn the_buckets_split_at_thirty_sixty_ninety_and_one_eighty() {
    for (age, bucket) in [
        (0, 0),
        (30, 0),
        (31, 1),
        (60, 1),
        (61, 2),
        (90, 2),
        (91, 3),
        (180, 3),
        (181, 4),
        (4000, 4),
    ] {
        assert_eq!(bucket_of(age), bucket, "age {age}");
    }
}

// ---------------------------------------------------------------------------
// No binary floating point
// ---------------------------------------------------------------------------

/// The turnaround arithmetic and its reads never use binary floating point
/// (requirement 6.4 and the money invariant): the sources name neither float type.
#[test]
fn turnaround_sources_use_no_binary_floating_point() {
    let double = ["f", "64"].concat();
    let single = ["f", "32"].concat();
    for (name, source) in [
        (
            "turnaround.rs",
            include_str!("../src/finance/inventory/turnaround.rs"),
        ),
        (
            "turnaround_data.rs",
            include_str!("../src/finance/inventory/turnaround_data.rs"),
        ),
        (
            "replenishment.rs",
            include_str!("../src/finance/inventory/replenishment.rs"),
        ),
    ] {
        for token in [&double, &single] {
            assert!(
                !source.contains(token.as_str()),
                "{name} mentions the float type {token}"
            );
        }
    }
}
