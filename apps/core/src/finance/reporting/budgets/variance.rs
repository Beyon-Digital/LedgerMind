//! Budget arithmetic. Amounts add and subtract exactly; the two divisions here
//! (a percentage, and an uplift by a percentage) are worked in whole
//! ten-thousandths and round half to even once.

use rust_decimal::Decimal;
use serde_json::{json, Value};

use crate::render::format_money;

/// Which way is good. A total of income less spending counts as revenue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Revenue,
    Expense,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Revenue => "REVENUE",
            Kind::Expense => "EXPENSE",
        }
    }

    /// `None` for a balance-sheet account, which has no budget.
    pub fn parse(account_type: &str) -> Option<Self> {
        [Kind::Revenue, Kind::Expense]
            .into_iter()
            .find(|k| k.as_str() == account_type)
    }

    /// A debit-positive movement in the account's natural sign.
    pub fn natural(self, movement: Decimal) -> Decimal {
        match self {
            Kind::Revenue => -movement,
            Kind::Expense => movement,
        }
    }
}

/// `amount` in ten-thousandths. Every amount here has at most four fractional
/// digits, so nothing is lost.
fn units(amount: Decimal) -> i128 {
    let mut amount = amount;
    amount.rescale(4);
    amount.mantissa()
}

/// `n / d` to the nearest whole number, halves to the even one.
fn div_half_even(n: i128, d: i128) -> i128 {
    let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
    let (whole, rest) = (n.div_euclid(d), n.rem_euclid(d));
    match (rest * 2).cmp(&d) {
        std::cmp::Ordering::Less => whole,
        std::cmp::Ordering::Greater => whole + 1,
        std::cmp::Ordering::Equal => whole + whole.rem_euclid(2),
    }
}

/// Budget against actual for one account, or one total, over some periods.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub kind: Kind,
    pub budget: Decimal,
    pub actual: Decimal,
}

impl Cell {
    pub fn new(kind: Kind, budget: Decimal, actual: Decimal) -> Self {
        Self {
            kind,
            budget,
            actual,
        }
    }

    pub fn variance(&self) -> Decimal {
        self.actual - self.budget
    }

    /// The variance as a percentage of the budget to two places, as text; `None`
    /// when nothing was budgeted.
    pub fn percent(&self) -> Option<String> {
        let budget = units(self.budget);
        if budget == 0 {
            return None;
        }
        let hundredths = div_half_even(units(self.variance()) * 10_000, budget);
        let sign = if hundredths < 0 { "-" } else { "" };
        let size = hundredths.unsigned_abs();
        Some(format!("{sign}{}.{:02}", size / 100, size % 100))
    }

    /// More income, or less spending, than budgeted is favourable.
    pub fn outcome(&self) -> &'static str {
        let better = match self.kind {
            Kind::Revenue => self.variance(),
            Kind::Expense => -self.variance(),
        };
        if better.is_zero() {
            "ON_BUDGET"
        } else if better > Decimal::ZERO {
            "FAVOURABLE"
        } else {
            "UNFAVOURABLE"
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "budget": format_money(&self.budget),
            "actual": format_money(&self.actual),
            "variance": format_money(&self.variance()),
            "variance_percent": self.percent(),
            "outcome": self.outcome(),
        })
    }
}

/// One total: `kind`'s good direction over the sums of its parts.
pub fn total(kind: Kind, cells: impl IntoIterator<Item = Cell>) -> Cell {
    cells
        .into_iter()
        .fold(Cell::new(kind, Decimal::ZERO, Decimal::ZERO), |sum, c| {
            Cell::new(kind, sum.budget + c.budget, sum.actual + c.actual)
        })
}

/// Income less spending.
pub fn net(revenue: Cell, expense: Cell) -> Cell {
    Cell::new(
        Kind::Revenue,
        revenue.budget - expense.budget,
        revenue.actual - expense.actual,
    )
}

/// `amount` raised by `percent` (which may have four fractional digits), rounded
/// half to even to four places.
pub fn uplift(amount: Decimal, percent: Decimal) -> Decimal {
    let factor = units(Decimal::ONE_HUNDRED + percent);
    let raised = div_half_even(units(amount) * factor, 1_000_000);
    Decimal::from_i128_with_scale(raised, 4)
}

#[cfg(test)]
mod props {
    use proptest::prelude::*;

    use super::*;

    fn amount() -> impl Strategy<Value = Decimal> {
        prop_oneof![
            4 => (-9_999_999_999_999i64..9_999_999_999_999).prop_map(|u| Decimal::new(u, 4)),
            1 => (-200i64..200).prop_map(|u| Decimal::new(u, 4)),
            1 => Just(Decimal::ZERO),
        ]
    }

    /// Whether `rounded` is `exact_n / exact_d` to the nearest whole number with
    /// halves to even, checked without dividing.
    fn is_half_even(rounded: i128, n: i128, d: i128) -> bool {
        let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
        let off = (n - rounded * d).abs() * 2;
        off < d || (off == d && rounded % 2 == 0)
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Property 19: the variance is actual less budget exactly, its
        /// percentage is that over the budget rounded half to even to two places
        /// and missing when the budget is zero, totals are the sums of their
        /// rows, and an uplift of `u` gives the amount times `1 + u/100` rounded
        /// half to even to four places.
        ///
        /// Validates: Requirements 11.1, 11.3, 11.4
        #[test]
        fn property_19_budget_arithmetic(
            rows in prop::collection::vec((any::<bool>(), amount(), amount()), 0..20),
            prior in amount(),
            percent in -1_000_000i64..=10_000_000,
        ) {
            let cells: Vec<Cell> = rows
                .iter()
                .map(|(revenue, budget, actual)| {
                    let kind = if *revenue { Kind::Revenue } else { Kind::Expense };
                    Cell::new(kind, *budget, *actual)
                })
                .collect();
            for c in &cells {
                prop_assert_eq!(c.variance() + c.budget, c.actual);
                match c.percent() {
                    None => prop_assert!(c.budget.is_zero()),
                    Some(text) => {
                        let shown: Decimal = text.parse().unwrap();
                        prop_assert_eq!(shown.scale(), 2);
                        let hundredths = shown.mantissa();
                        let (n, d) = (units(c.variance()) * 10_000, units(c.budget));
                        prop_assert!(is_half_even(hundredths, n, d), "{c:?} {text}");
                    }
                }
                let good = match c.kind {
                    Kind::Revenue => c.actual > c.budget,
                    Kind::Expense => c.actual < c.budget,
                };
                prop_assert_eq!(c.outcome() == "FAVOURABLE", good);
                prop_assert_eq!(c.outcome() == "ON_BUDGET", c.actual == c.budget);
            }
            let of = |kind: Kind| cells.iter().copied().filter(move |c| c.kind == kind);
            let revenue = total(Kind::Revenue, of(Kind::Revenue));
            let expense = total(Kind::Expense, of(Kind::Expense));
            let sum = |kind: Kind| of(kind).map(|c| c.actual).sum::<Decimal>();
            prop_assert_eq!(revenue.actual, sum(Kind::Revenue));
            prop_assert_eq!(expense.actual, sum(Kind::Expense));
            let net = net(revenue, expense);
            prop_assert_eq!(net.variance(), revenue.variance() - expense.variance());

            let raised = uplift(prior, Decimal::new(percent, 4));
            let factor = i128::from(percent) + 1_000_000;
            prop_assert!(raised.scale() <= 4);
            prop_assert!(is_half_even(units(raised), units(prior) * factor, 1_000_000));
        }
    }

    #[test]
    fn percentages_round_halves_to_even() {
        let cell = |budget: i64, actual: i64| {
            Cell::new(Kind::Expense, Decimal::from(budget), Decimal::from(actual))
        };
        // 1/800 is 0.125%, 3/800 is 0.375%.
        assert_eq!(cell(800, 801).percent().as_deref(), Some("0.12"));
        assert_eq!(cell(800, 803).percent().as_deref(), Some("0.38"));
        assert_eq!(cell(800, 799).percent().as_deref(), Some("-0.12"));
        assert_eq!(cell(0, 5).percent(), None);
        assert_eq!(cell(-100, -50).percent().as_deref(), Some("-50.00"));
    }
}
