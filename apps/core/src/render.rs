//! Exact boundary rendering — Monetary_Strings and isoformat timestamps.
//!
//! Port of `finops_api.graphql.money.format_money` plus the timestamp
//! rendering implied by Python's `datetime.isoformat()` on the read path.
//!
//! Invariants (Requirement 5.4/5.5):
//! - Money renders as an exact decimal string with **exactly four fractional
//!   digits**, quantized with banker's rounding (ROUND_HALF_EVEN — Python's
//!   `Decimal.quantize` default), and **never** passes through a binary float
//!   (type-level guarantee: only `Decimal`/string arithmetic appears here).
//! - Timestamps render UTC with a `+00:00` offset, omitting the fractional
//!   part entirely when microseconds are zero and printing exactly six
//!   fractional digits otherwise (Python `isoformat()` semantics).

use rust_decimal::{Decimal, RoundingStrategy};

/// The quantization scale fixing every Monetary_String to four fractional
/// digits (`NUMERIC(28, 4)`).
pub const FOUR_PLACES: u32 = 4;

/// Render a monetary `Decimal` as an exact four-decimal Monetary_String.
///
/// Values read from `NUMERIC(28, 4)` already carry at most four fractional
/// digits, so quantization is value-preserving (padding only); inputs with
/// more precision round half-to-even exactly like the reference
/// `Decimal.quantize(Decimal("0.0001"))`.
pub fn format_money(value: &Decimal) -> String {
    let q = value.round_dp_with_strategy(FOUR_PLACES, RoundingStrategy::MidpointNearestEven);
    // Render manually: rust_decimal's Display drops trailing zeros when the
    // parsed scale was below 4 (e.g. "1200"), so force exactly four
    // fractional digits from mantissa/scale — no floats involved.
    let scale = q.scale() as usize;
    let mantissa = q.mantissa().unsigned_abs();
    let scaled = mantissa * 10u128.pow((FOUR_PLACES as usize - scale) as u32);
    let digits = scaled.to_string();
    let padded = format!(
        "{}{digits}",
        "0".repeat(5usize.saturating_sub(digits.len()))
    );
    let (int_part, frac_part) = padded.split_at(padded.len() - FOUR_PLACES as usize);
    let sign = if q.is_sign_negative() { "-" } else { "" };
    format!("{sign}{int_part}.{frac_part}")
}

/// Decimals of an amount a customer reads (ADR-0019).
pub const PRINTED_PLACES: u32 = 2;

/// An amount as a customer document prints it: two decimals, rounded half away
/// from zero, digits grouped (lakh and crore for INR, thousands otherwise).
/// Only for documents, the customer page and customer email; the wire and the
/// books keep [`format_money`].
pub fn format_money_printed(value: &Decimal, currency: &str) -> String {
    let four = format_money(
        &value.round_dp_with_strategy(PRINTED_PLACES, RoundingStrategy::MidpointAwayFromZero),
    );
    // Rounded already, so the last two of the four digits are zeros.
    let two = &four[..four.len() - 2];
    let (sign, digits) = match two.strip_prefix('-') {
        Some(rest) if rest != "0.00" => ("-", rest),
        Some(rest) => ("", rest),
        None => ("", two),
    };
    let (whole, fraction) = digits.split_at(digits.len() - 3);
    let step = if currency == "INR" { 2 } else { 3 };
    let mut grouped = String::with_capacity(whole.len() + 8);
    for (i, c) in whole.chars().enumerate() {
        let left = whole.len() - i;
        // A separator before the last three digits, then every `step`.
        if i > 0 && left >= 3 && (left - 3) % step == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{sign}{grouped}{fraction}")
}

/// Render a UTC instant exactly like Python `datetime.isoformat()` on the
/// reference path: `YYYY-MM-DDTHH:MM:SS[.ffffff]+00:00`.
pub fn format_utc_isoformat(t: chrono::DateTime<chrono::Utc>) -> String {
    use chrono::Timelike;
    let base = t.format("%Y-%m-%dT%H:%M:%S").to_string();
    let micros = t.nanosecond() / 1_000;
    if micros == 0 {
        format!("{base}+00:00")
    } else {
        format!("{base}.{micros:06}+00:00")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::str::FromStr;

    fn config() -> ProptestConfig {
        ProptestConfig::with_cases(256)
    }

    #[test]
    fn printed_amounts_have_two_decimals_and_grouped_digits() {
        let cases = [
            ("1234567.005", "INR", "12,34,567.01"),
            ("1234567.005", "USD", "1,234,567.01"),
            ("100000", "INR", "1,00,000.00"),
            ("999.994", "INR", "999.99"),
            ("1000", "EUR", "1,000.00"),
            ("0.005", "INR", "0.01"),
            ("-0.004", "INR", "0.00"),
            ("-54321.5", "INR", "-54,321.50"),
        ];
        for (raw, currency, printed) in cases {
            let value = Decimal::from_str(raw).unwrap();
            assert_eq!(format_money_printed(&value, currency), printed);
        }
    }

    #[test]
    fn matches_python_reference_vectors() {
        // Captured verbatim from the reference implementation:
        // str(Decimal(x).quantize(Decimal("0.0001")))
        let cases = [
            ("1200", "1200.0000"),
            ("1200.5", "1200.5000"),
            ("1200.00004", "1200.0000"), // truncation-free pad
            ("-318204.1", "-318204.1000"),
            ("0", "0.0000"),
            ("0.00005", "0.0000"), // half-even rounds DOWN
            ("0.00015", "0.0002"), // half-even rounds UP (even target)
            ("99999999999999999999.99995", "100000000000000000000.0000"),
        ];
        for (input, expected) in cases {
            let d = Decimal::from_str(input).unwrap();
            assert_eq!(format_money(&d), expected, "input {input}");
        }
    }

    // Property 8: exact-decimal passthrough — values with ≤4 fractional
    // digits round-trip value-identically; output ALWAYS carries exactly
    // four fractional digits; no f64 participates (only Decimal/string).
    // Validates: Requirements 5.4, 5.5
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn passthrough_preserves_value_exactly(
            whole in any::<i64>(),
            frac in 0u32..10_000u32,
            negative in proptest::bool::ANY,
        ) {
            // Construct an exact 4-dp decimal without ever touching f64.
            let magnitude = Decimal::from_i128_with_scale(
                (whole.unsigned_abs() as i128) * 10_000 + frac as i128,
                4,
            );
            let value = if negative { -magnitude } else { magnitude };
            let rendered = format_money(&value);

            // Exactly four fractional digits…
            let dot = rendered.rfind('.').expect("decimal point present");
            prop_assert_eq!(rendered.len() - dot - 1, FOUR_PLACES as usize);
            // …and the value round-trips through Decimal unchanged.
            let back = Decimal::from_str(&rendered).unwrap();
            prop_assert_eq!(back, value);
            // Sign preserved.
            prop_assert_eq!(rendered.starts_with('-'), negative);
        }

        #[test]
        fn rounding_is_half_even(
            whole in any::<i64>(),
            frac in 0u32..100_000u32, // 5 dp so the last digit may need rounding
        ) {
            let value = Decimal::from_i128_with_scale(
                (whole.abs() as i128) * 100_000 + frac as i128,
                5,
            );
            let rendered = format_money(&value);
            let back = Decimal::from_str(&rendered).unwrap();

            let dot = rendered.rfind('.').unwrap();
            prop_assert_eq!(rendered.len() - dot - 1, FOUR_PLACES as usize);

            // |rendered*10^4 − value*10^4| ≤ 0.5 and ties go to even.
            let diff = (back * Decimal::new(10_000, 0) - value * Decimal::new(10_000, 0))
                .abs();
            prop_assert!(diff <= Decimal::new(5, 1), "{value} -> {rendered}");
            if diff == Decimal::new(5, 1) {
                // Exact tie: the kept last digit must be even.
                let kept = rendered.as_bytes()[dot + 4] as char;
                prop_assert!(kept.to_digit(10).unwrap().is_multiple_of(2), "tie {value} -> {rendered}");
            }
        }
    }

    #[test]
    fn timestamps_match_python_isoformat() {
        use chrono::TimeZone;
        let t0 = chrono::Utc.with_ymd_and_hms(2026, 1, 20, 12, 0, 0).unwrap();
        assert_eq!(format_utc_isoformat(t0), "2026-01-20T12:00:00+00:00");
        let t1 = t0 + chrono::Duration::microseconds(123_456);
        assert_eq!(format_utc_isoformat(t1), "2026-01-20T12:00:00.123456+00:00");
    }
}
