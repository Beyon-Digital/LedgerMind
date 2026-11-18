//! Pure input validation for the admin API (no I/O).

use rust_decimal::Decimal;
use std::str::FromStr;

use super::error::AdminError;

/// `^[a-z0-9][a-z0-9_-]{1,62}$` — plan and provider codes.
pub fn valid_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    if !(2..=63).contains(&bytes.len()) {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
}

pub fn require_code(code: &str) -> Result<String, AdminError> {
    let code = code.trim();
    if valid_code(code) {
        Ok(code.to_string())
    } else {
        Err(AdminError::invalid(
            "code must match ^[a-z0-9][a-z0-9_-]{1,62}$",
        ))
    }
}

/// ISO-4217 shape: exactly three upper-case ASCII letters.
pub fn valid_currency(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|b| b.is_ascii_uppercase())
}

/// Parse a plain positive decimal string with at most four fractional digits
/// (the `NUMERIC(28,4)` scale). No sign, exponent, whitespace or separators.
pub fn parse_amount(raw: &str) -> Result<Decimal, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("amount is required".to_string());
    }
    if text.len() > 40 {
        return Err("amount is too long".to_string());
    }
    let (int_part, frac_part) = match text.split_once('.') {
        Some((int_part, frac_part)) => {
            if frac_part.is_empty() {
                return Err("amount must be a plain decimal such as 499.00".to_string());
            }
            (int_part, frac_part)
        }
        None => (text, ""),
    };
    if int_part.is_empty()
        || !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("amount must be a plain decimal such as 499.00".to_string());
    }
    if frac_part.len() > 4 {
        return Err("amount allows at most 4 decimal places".to_string());
    }
    // NUMERIC(28,4) leaves 24 integer digits.
    if int_part.trim_start_matches('0').len() > 24 {
        return Err("amount is too large".to_string());
    }
    let value = Decimal::from_str(text).map_err(|_| "amount is not a valid number".to_string())?;
    if value <= Decimal::ZERO {
        return Err("amount must be greater than zero".to_string());
    }
    Ok(value)
}

/// Trim and bound a free-text field.
pub fn clean_text(
    field: &str,
    value: &str,
    max_chars: usize,
    allow_empty: bool,
) -> Result<String, AdminError> {
    let value = value.trim();
    if value.is_empty() && !allow_empty {
        return Err(AdminError::invalid(format!("{field} must not be empty")));
    }
    if value.chars().count() > max_chars {
        return Err(AdminError::invalid(format!(
            "{field} must be at most {max_chars} characters"
        )));
    }
    if value.chars().any(|c| c.is_control() && c != '\n') {
        return Err(AdminError::invalid(format!(
            "{field} contains control characters"
        )));
    }
    Ok(value.to_string())
}

/// Moderation reason required by every suspend/deactivate style action.
pub fn require_reason(reason: &str) -> Result<String, AdminError> {
    clean_text("reason", reason, 500, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_code_matches_documented_regex() {
        for ok in ["pro", "a1", "0x", "team-plus_2", &"a".repeat(63)] {
            assert!(valid_code(ok), "{ok}");
        }
        for bad in [
            "",
            "a",
            "-pro",
            "_pro",
            "Pro",
            "pro plan",
            "pro.plan",
            "pro/plan",
            "plän",
            &"a".repeat(64),
        ] {
            assert!(!valid_code(bad), "{bad}");
        }
        assert!(require_code("  pro  ").is_ok());
        assert!(require_code("PRO").is_err());
    }

    #[test]
    fn currency_is_three_uppercase_letters() {
        assert!(valid_currency("INR"));
        for bad in ["inr", "IN", "INRR", "I1R", "", "İNR"] {
            assert!(!valid_currency(bad), "{bad}");
        }
    }

    #[test]
    fn amounts_accept_up_to_four_places() {
        for (raw, canonical) in [
            ("499", "499"),
            ("499.00", "499.00"),
            ("0.0001", "0.0001"),
            ("1234.5678", "1234.5678"),
            (" 10.5 ", "10.5"),
        ] {
            assert_eq!(
                parse_amount(raw).unwrap(),
                Decimal::from_str(canonical).unwrap(),
                "{raw}"
            );
        }
    }

    #[test]
    fn amounts_reject_excess_precision_and_non_positive_values() {
        for bad in [
            "499.00001",
            "0",
            "0.0000",
            "-1",
            "+1",
            "1e3",
            "1,000",
            ".5",
            "5.",
            "abc",
            "",
            "  ",
            "1 000",
            "0x10",
            "NaN",
            "1.2.3",
        ] {
            assert!(parse_amount(bad).is_err(), "{bad:?} must be rejected");
        }
        assert!(parse_amount(&"9".repeat(25)).is_err());
        assert!(parse_amount(&format!("{}.0001", "9".repeat(24))).is_ok());
    }

    #[test]
    fn clean_text_bounds_and_trims() {
        assert_eq!(clean_text("name", "  Pro  ", 10, false).unwrap(), "Pro");
        assert!(clean_text("name", "   ", 10, false).is_err());
        assert_eq!(clean_text("description", "  ", 10, true).unwrap(), "");
        assert!(clean_text("name", "12345678901", 10, false).is_err());
        assert!(clean_text("name", "a\u{0007}b", 10, false).is_err());
        assert!(require_reason("").is_err());
        assert!(require_reason("abuse report #12").is_ok());
    }
}
