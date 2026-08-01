use std::str::FromStr;

use finops_core::{MONETARY_SCALE, Monetary};
use proptest::prelude::*;
use rust_decimal::Decimal;

const MAX_UNSCALED_NUMERIC_28_4: i128 = 9_999_999_999_999_999_999_999_999_999;
const MIN_UNSCALED_NUMERIC_28_4: i128 = -MAX_UNSCALED_NUMERIC_28_4;

/// Independent reference rendering of Python's `format_money` for a value that
/// has already passed through a `NUMERIC(28,4)` column. Using the scaled integer
/// directly keeps the Legacy oracle separate from `Decimal`'s display logic.
fn legacy_format_money(unscaled: i128) -> String {
    let sign = if unscaled < 0 { "-" } else { "" };
    let magnitude = unscaled.unsigned_abs();
    let integer = magnitude / 10_000;
    let fraction = magnitude % 10_000;
    format!("{sign}{integer}.{fraction:04}")
}

fn assert_money_round_trip(unscaled: i128) {
    let database_value = Decimal::from_i128_with_scale(unscaled, MONETARY_SCALE);
    let expected_render = legacy_format_money(unscaled);

    // Database -> domain preserves the exact value and fixes the domain scale.
    let from_database = Monetary::from_db(database_value);
    assert_eq!(from_database.as_decimal(), database_value);
    assert_eq!(from_database.as_decimal().scale(), MONETARY_SCALE);
    assert_eq!(from_database.render(), expected_render);

    // Database string -> domain -> rendered string is equivalent to Legacy.
    let from_string = Monetary::try_from_str(&database_value.to_string())
        .expect("every generated NUMERIC(28,4) value must parse");
    assert_eq!(from_string, from_database);
    assert_eq!(from_string.as_decimal().scale(), MONETARY_SCALE);
    assert_eq!(from_string.render(), expected_render);

    // Rendered string -> database decimal -> domain is an exact round trip.
    let rendered_database_value =
        Decimal::from_str(&from_database.render()).expect("rendered money must be decimal text");
    assert_eq!(rendered_database_value, database_value);
    assert_eq!(rendered_database_value.scale(), MONETARY_SCALE);
    assert_eq!(Monetary::from_db(rendered_database_value), from_database);
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        max_shrink_iters: 4096,
        .. ProptestConfig::default()
    })]

    /// Feature: unified-rust-backend, Property P3: money round-trips exactly
    /// across the full `NUMERIC(28,4)` range.
    ///
    /// Every generated case checks an arbitrary full-range value, arbitrary
    /// values of both signs, zero, and both magnitude extremes. This makes
    /// sign and boundary coverage deterministic rather than probabilistic.
    ///
    /// **Validates: Requirements 5.1, 5.2, 5.3, 5.4, 5.5**
    #[test]
    fn money_round_trips_and_renders_like_legacy_format_money(
        arbitrary in MIN_UNSCALED_NUMERIC_28_4..=MAX_UNSCALED_NUMERIC_28_4,
        positive in 1_i128..=MAX_UNSCALED_NUMERIC_28_4,
        negative_magnitude in 1_i128..=MAX_UNSCALED_NUMERIC_28_4,
    ) {
        let generated_values = [
            arbitrary,
            positive,
            -negative_magnitude,
            0,
            MIN_UNSCALED_NUMERIC_28_4,
            MAX_UNSCALED_NUMERIC_28_4,
        ];

        for unscaled in generated_values {
            assert_money_round_trip(unscaled);
        }
    }
}
