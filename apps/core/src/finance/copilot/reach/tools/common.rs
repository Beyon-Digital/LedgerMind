//! Strict argument handling shared by the reach tools. Unknown keys are refused,
//! numbers must be decimal strings at the calculator's exact scales (never
//! rounded), and text is bounded and free of control characters. Every helper
//! is idempotent, so `normalise(normalise(x)) == normalise(x)`.

use rust_decimal::Decimal;
use serde_json::{Map, Value};
use uuid::Uuid;

use super::super::tool::ReachError;

fn invalid(msg: impl Into<String>) -> ReachError {
    ReachError::Invalid(msg.into())
}

/// The argument object.
pub fn object<'a>(raw: &'a Value, what: &str) -> Result<&'a Map<String, Value>, ReachError> {
    raw.as_object()
        .ok_or_else(|| invalid(format!("{what} must be an object")))
}

/// Refuse any key not in `allowed`.
pub fn only_keys(o: &Map<String, Value>, allowed: &[&str], what: &str) -> Result<(), ReachError> {
    for key in o.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(invalid(format!("unknown field {key} in {what}")));
        }
    }
    Ok(())
}

/// A pinned field: absent, or exactly the pinned value (so a normalised payload
/// re-normalises to itself); anything else is refused.
pub fn pinned(o: &Map<String, Value>, key: &str, value: &str) -> Result<(), ReachError> {
    match o.get(key) {
        None => Ok(()),
        Some(Value::String(s)) if s == value => Ok(()),
        Some(_) => Err(invalid(format!("{key} cannot be set"))),
    }
}

/// Bounded text without control characters. `None` when absent and optional.
pub fn text(
    o: &Map<String, Value>,
    key: &str,
    max: usize,
    required: bool,
) -> Result<Option<String>, ReachError> {
    match o.get(key) {
        None | Some(Value::Null) if !required => Ok(None),
        None | Some(Value::Null) => Err(invalid(format!("{key} is required"))),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.chars().any(|c| c.is_control() || is_invisible_format(c)) {
                return Err(invalid(format!("{key} contains control characters")));
            }
            if required && t.is_empty() {
                return Err(invalid(format!("{key} is required")));
            }
            if t.chars().count() > max {
                return Err(invalid(format!("{key} is longer than {max} characters")));
            }
            Ok(Some(t.to_string()))
        }
        Some(_) => Err(invalid(format!("{key} must be text"))),
    }
}

/// Invisible formatting a person reviewing the text cannot see: bidirectional
/// overrides and isolates, directional and zero-width marks, soft hyphen and
/// line/paragraph separators. Refused (not stripped) so normalisation stays a
/// fixed point and the approver sees exactly what is stored.
fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// A UUID, canonicalised to lowercase hyphenated form.
pub fn uuid(o: &Map<String, Value>, key: &str) -> Result<Uuid, ReachError> {
    o.get(key)
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s.trim()).ok())
        .ok_or_else(|| invalid(format!("{key} must be an id")))
}

/// A 3-letter uppercase currency code.
pub fn currency(o: &Map<String, Value>, key: &str) -> Result<String, ReachError> {
    let c = o
        .get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_uppercase())
        .ok_or_else(|| invalid(format!("{key} is required")))?;
    let code = crate::finance::context::values::CurrencyCode::parse(&c)
        .map_err(|_| invalid(format!("{key} must be a 3-letter currency code")))?;
    code.metadata()
        .map_err(|_| invalid(format!("{key} is not a supported currency")))?;
    Ok(code.as_str().to_string())
}

/// An exact decimal given as a string, at most `max_scale` places, inside
/// `[min, max]` (`min_exclusive` makes the lower bound strict). Never rounded;
/// canonicalised with `normalize` so "10", "10.0" and "10.0000" agree.
pub fn decimal(
    o: &Map<String, Value>,
    key: &str,
    max_scale: u32,
    min: Decimal,
    min_exclusive: bool,
    max: Option<Decimal>,
) -> Result<Option<Decimal>, ReachError> {
    let raw = match o.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) => s.trim(),
        Some(_) => return Err(invalid(format!("{key} must be a decimal string"))),
    };
    let d = Decimal::from_str_exact(raw)
        .map_err(|_| invalid(format!("{key} is not a decimal")))?
        .normalize();
    if d.scale() > max_scale {
        return Err(invalid(format!(
            "{key} has more than {max_scale} decimal places"
        )));
    }
    if d < min || (min_exclusive && d == min) {
        return Err(invalid(format!("{key} is out of range")));
    }
    if let Some(max) = max {
        if d > max {
            return Err(invalid(format!("{key} is out of range")));
        }
    }
    Ok(Some(d))
}

/// A tax code token.
pub fn tax_code(o: &Map<String, Value>, key: &str) -> Result<Option<String>, ReachError> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty()
                || t.len() > 32
                || !t
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            {
                return Err(invalid(format!("{key} is not a tax code")));
            }
            Ok(Some(t.to_string()))
        }
        Some(_) => Err(invalid(format!("{key} must be text"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn decimals_are_exact_never_rounded() {
        let o = obj(json!({"q": "10.00000000", "bad": "1.123456789", "f": 1.5, "n": "-1"}));
        assert_eq!(
            decimal(&o, "q", 8, Decimal::ZERO, true, None)
                .unwrap()
                .unwrap()
                .to_string(),
            "10"
        );
        assert!(decimal(&o, "bad", 8, Decimal::ZERO, true, None).is_err());
        assert!(decimal(&o, "f", 8, Decimal::ZERO, true, None).is_err());
        assert!(decimal(&o, "n", 8, Decimal::ZERO, false, None).is_err());
    }

    // Property 6: decimal canonicalisation is idempotent and value-preserving.
    // Validates: Requirements 2.1, 2.3
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn decimal_canonical_form_is_a_fixed_point(int in 0u64..1_000_000, frac in 0u32..100_000_000, zeros in 0usize..4) {
            let raw = format!("{int}.{frac:08}{}", "0".repeat(zeros));
            let o = obj(json!({"x": raw}));
            if let Ok(Some(d)) = decimal(&o, "x", 8, Decimal::ZERO, false, None) {
                let again = obj(json!({"x": d.to_string()}));
                let d2 = decimal(&again, "x", 8, Decimal::ZERO, false, None).unwrap().unwrap();
                prop_assert_eq!(d, d2);
                prop_assert_eq!(d.to_string(), d2.to_string());
                prop_assert_eq!(Decimal::from_str_exact(&raw).unwrap(), d);
            }
        }
    }

    #[test]
    fn text_refuses_control_characters_and_bounds_length() {
        let o = obj(json!({"a": "ok", "b": "bad\u{0007}", "c": "x".repeat(10)}));
        assert_eq!(text(&o, "a", 5, true).unwrap().as_deref(), Some("ok"));
        assert!(text(&o, "b", 50, true).is_err());
        assert!(text(&o, "c", 5, true).is_err());
        assert!(text(&o, "missing", 5, true).is_err());
        assert_eq!(text(&o, "missing", 5, false).unwrap(), None);
    }

    #[test]
    fn text_refuses_invisible_formatting() {
        for bad in [
            "a\u{202E}b",
            "a\u{200B}b",
            "a\u{2066}b",
            "a\u{2028}b",
            "a\u{FEFF}b",
        ] {
            let o = obj(json!({ "t": bad }));
            assert!(text(&o, "t", 50, true).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn currency_must_be_supported() {
        assert_eq!(currency(&obj(json!({"c": "inr"})), "c").unwrap(), "INR");
        assert!(currency(&obj(json!({"c": "XQZ"})), "c").is_err());
        assert!(currency(&obj(json!({"c": "RS"})), "c").is_err());
    }

    #[test]
    fn pins_accept_only_the_pinned_value() {
        assert!(pinned(&obj(json!({})), "kind", "INVOICE").is_ok());
        assert!(pinned(&obj(json!({"kind": "INVOICE"})), "kind", "INVOICE").is_ok());
        assert!(pinned(&obj(json!({"kind": "CREDIT_NOTE"})), "kind", "INVOICE").is_err());
    }
}
