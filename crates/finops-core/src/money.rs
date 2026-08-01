//! Exact-decimal monetary values at the persistence and presentation boundaries.

use std::error::Error;
use std::fmt;
use std::str::FromStr;

use rust_decimal::{Decimal, RoundingStrategy};

/// The fixed scale of every [`Monetary`] value and every `NUMERIC(28,4)` column.
pub const MONETARY_SCALE: u32 = 4;

const MAX_UNSCALED: i128 = 9_999_999_999_999_999_999_999_999_999;

/// An exact monetary amount whose decimal scale is always four.
///
/// Construction is intentionally restricted to [`Monetary::from_db`] and
/// [`Monetary::try_from_str`], so callers cannot bypass the scale invariant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Monetary(Decimal);

/// A failure to construct a [`Monetary`] value from text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoneyError {
    /// The input is not representable by the exact decimal implementation.
    InvalidDecimal { value: String },
    /// The rounded value exceeds the magnitude accepted by `NUMERIC(28,4)`.
    OutOfRange { value: String },
}

impl fmt::Display for MoneyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDecimal { value } => {
                write!(formatter, "invalid monetary decimal: {value:?}")
            }
            Self::OutOfRange { value } => write!(
                formatter,
                "monetary value is outside the NUMERIC(28,4) range: {value:?}"
            ),
        }
    }
}

impl Error for MoneyError {}

impl Monetary {
    /// Constructs a monetary amount read from a `NUMERIC(28,4)` column.
    ///
    /// The database contract guarantees at most 24 integer digits. A value
    /// outside that contract indicates a schema or driver defect and panics
    /// rather than allowing an invalid domain value to escape.
    #[must_use]
    pub fn from_db(value: Decimal) -> Self {
        let rounded = round_to_monetary_scale(value);
        assert!(
            is_within_numeric_bounds(rounded),
            "database monetary value {value} is outside the NUMERIC(28,4) range"
        );
        Self(with_exact_scale(rounded))
    }

    /// Parses, rounds, and validates an exact decimal monetary amount.
    ///
    /// Rounding uses midpoint-to-even, matching Python `Decimal.quantize`'s
    /// default strategy used by the captured Legacy formatter. Inputs whose
    /// rounded magnitude exceeds `NUMERIC(28,4)` are rejected.
    pub fn try_from_str(value: &str) -> Result<Self, MoneyError> {
        let parsed = Decimal::from_str(value).map_err(|_| MoneyError::InvalidDecimal {
            value: value.to_owned(),
        })?;
        let rounded = round_to_monetary_scale(parsed);
        if !is_within_numeric_bounds(rounded) {
            return Err(MoneyError::OutOfRange {
                value: value.to_owned(),
            });
        }
        Ok(Self(with_exact_scale(rounded)))
    }

    /// Renders exactly four fractional digits, matching Legacy `format_money`.
    #[must_use]
    pub fn render(&self) -> String {
        format!("{:.4}", self.0)
    }

    /// Returns the exact decimal representation.
    #[must_use]
    pub fn as_decimal(&self) -> Decimal {
        self.0
    }
}

fn max_magnitude() -> Decimal {
    Decimal::from_i128_with_scale(MAX_UNSCALED, MONETARY_SCALE)
}

fn is_within_numeric_bounds(value: Decimal) -> bool {
    let maximum = max_magnitude();
    value >= -maximum && value <= maximum
}

fn round_to_monetary_scale(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(MONETARY_SCALE, RoundingStrategy::MidpointNearestEven)
}

fn with_exact_scale(mut value: Decimal) -> Decimal {
    value.rescale(MONETARY_SCALE);
    debug_assert_eq!(value.scale(), MONETARY_SCALE);
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_always_sets_scale_to_four() {
        for input in ["0", "1200", "-318204.1", "0.0001"] {
            let money = Monetary::try_from_str(input).expect("valid monetary value");
            assert_eq!(money.as_decimal().scale(), MONETARY_SCALE);
        }

        let from_db = Monetary::from_db(Decimal::from_str("42").expect("valid decimal"));
        assert_eq!(from_db.as_decimal().scale(), MONETARY_SCALE);
    }

    #[test]
    fn parsing_uses_legacy_midpoint_to_even_rounding() {
        assert_eq!(
            Monetary::try_from_str("1.23445")
                .expect("valid amount")
                .render(),
            "1.2344"
        );
        assert_eq!(
            Monetary::try_from_str("1.23455")
                .expect("valid amount")
                .render(),
            "1.2346"
        );
    }

    #[test]
    fn parsing_rejects_invalid_and_out_of_range_values() {
        assert_eq!(
            Monetary::try_from_str("not-money"),
            Err(MoneyError::InvalidDecimal {
                value: "not-money".to_owned()
            })
        );
        assert_eq!(
            Monetary::try_from_str("1000000000000000000000000.0000"),
            Err(MoneyError::OutOfRange {
                value: "1000000000000000000000000.0000".to_owned()
            })
        );
        assert_eq!(
            Monetary::try_from_str("-1000000000000000000000000.0000"),
            Err(MoneyError::OutOfRange {
                value: "-1000000000000000000000000.0000".to_owned()
            })
        );
    }

    #[test]
    #[should_panic(expected = "outside the NUMERIC(28,4) range")]
    fn from_db_fails_loudly_if_the_database_contract_is_broken() {
        let _ = Monetary::from_db(
            Decimal::from_str("1000000000000000000000000.0000").expect("valid decimal"),
        );
    }
}
