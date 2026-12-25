//! Two-decimal totals that add up on the page (ADR-0019). Pure.

use rust_decimal::{Decimal, RoundingStrategy};

use crate::render::PRINTED_PLACES;

/// An amount as it is printed.
pub fn round(value: &Decimal) -> Decimal {
    value.round_dp_with_strategy(PRINTED_PLACES, RoundingStrategy::MidpointAwayFromZero)
}

/// What the foot of a document prints.
/// `subtotal + taxes + rounding == total`, always.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Totals {
    pub lines: Vec<Decimal>,
    pub subtotal: Decimal,
    pub taxes: Vec<Decimal>,
    pub rounding: Decimal,
    pub total: Decimal,
    /// The total in the books, when the printed one is not the same.
    pub exact: Option<Decimal>,
}

/// `lines` are exact net amounts, `taxes` exact totals of the taxes charged,
/// `total` the exact amount in the books.
pub fn totals(lines: &[Decimal], taxes: &[Decimal], total: &Decimal) -> Totals {
    let lines: Vec<Decimal> = lines.iter().map(round).collect();
    let taxes: Vec<Decimal> = taxes.iter().map(round).collect();
    let subtotal: Decimal = lines.iter().sum();
    let printed = round(total);
    Totals {
        rounding: printed - subtotal - taxes.iter().sum::<Decimal>(),
        total: printed,
        exact: (printed != *total).then_some(*total),
        lines,
        subtotal,
        taxes,
    }
}

/// Split a printed total over the parts it is made of, so the printed parts add
/// up to it: each part is rounded down, and the hundredths left over go to the
/// parts that lost most.
pub fn allocate(total: Decimal, parts: &[Decimal]) -> Vec<Decimal> {
    let cent = Decimal::new(1, PRINTED_PLACES);
    let mut out: Vec<Decimal> = parts
        .iter()
        .map(|p| p.round_dp_with_strategy(PRINTED_PLACES, RoundingStrategy::ToNegativeInfinity))
        .collect();
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(parts[i] - out[i]), i));
    let mut left = total - out.iter().sum::<Decimal>();
    for i in order.into_iter().cycle() {
        if left < cent {
            break;
        }
        out[i] += cent;
        left -= cent;
    }
    out
}

/// A statement as it is printed: `opening + amounts == closing`, always.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub opening: Decimal,
    /// Each line's printed amount and the balance after it.
    pub lines: Vec<(Decimal, Decimal)>,
    pub closing: Decimal,
    pub exact: Option<Decimal>,
}

pub fn statement(opening: &Decimal, amounts: &[Decimal]) -> Statement {
    let mut exact = *opening;
    let mut balance = round(opening);
    let lines = amounts
        .iter()
        .map(|amount| {
            exact += amount;
            let after = round(&exact);
            let printed = after - balance;
            balance = after;
            (printed, after)
        })
        .collect();
    Statement {
        opening: round(opening),
        lines,
        closing: balance,
        exact: (balance != exact).then_some(exact),
    }
}

/// A quantity or a unit price: exact, trailing zeros dropped, at least `least`
/// decimals. Rates are not amounts and are never rounded.
pub fn rate(value: &Decimal, least: u32) -> String {
    let mut value = value.normalize();
    if value.scale() < least {
        value.rescale(least);
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn amounts(sign: std::ops::Range<i64>) -> impl Strategy<Value = Vec<Decimal>> {
        proptest::collection::vec(sign.prop_map(|n| Decimal::new(n, 4)), 0..20)
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Property 25: the page adds up. Validates: Requirement 2.4, ADR-0019.
        #[test]
        fn property_25_the_page_adds_up(
            lines in amounts(0..90_000_000), taxes in amounts(0..9_000_000),
            residual in -50i64..50,
        ) {
            let exact = lines.iter().chain(&taxes).sum::<Decimal>() + Decimal::new(residual, 4);
            let t = totals(&lines, &taxes, &exact);
            prop_assert_eq!(t.lines.iter().sum::<Decimal>(), t.subtotal);
            prop_assert_eq!(
                t.subtotal + t.taxes.iter().sum::<Decimal>() + t.rounding,
                t.total
            );
            prop_assert!((t.total - exact).abs() <= Decimal::new(5, 3));
            prop_assert_eq!(t.exact, (t.total != exact).then_some(exact));
            for printed in t.lines.iter().chain(&t.taxes).chain([&t.total]) {
                prop_assert_eq!(*printed, printed.round_dp(2));
            }
            // A tax split by rate still adds up to the tax that was printed.
            let whole = round(&lines.iter().sum::<Decimal>());
            if !lines.is_empty() {
                let split = allocate(whole, &lines);
                prop_assert_eq!(split.iter().sum::<Decimal>(), whole);
                for (part, exact) in split.iter().zip(&lines) {
                    prop_assert!((part - exact).abs() < Decimal::new(1, 2));
                }
            }
        }

        /// Property 26: a statement adds up. Validates: Requirement 2.7, ADR-0019.
        #[test]
        fn property_26_a_statement_adds_up(
            opening in -9_000_000i64..9_000_000, moves in amounts(-9_000_000..9_000_000),
        ) {
            let opening = Decimal::new(opening, 4);
            let s = statement(&opening, &moves);
            let printed: Decimal = s.lines.iter().map(|(amount, _)| amount).sum();
            prop_assert_eq!(s.opening + printed, s.closing);
            let exact = opening + moves.iter().sum::<Decimal>();
            prop_assert_eq!(s.closing, round(&exact));
            prop_assert_eq!(s.exact, (s.closing != exact).then_some(exact));
        }
    }

    #[test]
    fn a_rate_is_printed_exactly() {
        let printed = |raw: &str, least| rate(&raw.parse().unwrap(), least);
        assert_eq!(printed("0.03750000", 2), "0.0375");
        assert_eq!(printed("1200.00000000", 2), "1200.00");
        assert_eq!(printed("3.00000000", 0), "3");
        assert_eq!(printed("100", 0), "100");
    }
}
