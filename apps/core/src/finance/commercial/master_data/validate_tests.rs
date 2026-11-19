//! Tests for `validate.rs`, kept out of that file because the container
//! suite `#[path]`-includes it and has no `proptest`.
use super::validate::*;
use crate::tax::gst::valid_gstin;
use proptest::prelude::*;
use rust_decimal::Decimal;
use std::str::FromStr;

// A valid GSTIN built from a state code and a PAN: the check digit is
// computed with the same base-36 algorithm `valid_gstin` verifies.
fn with_check_digit(body14: &str) -> String {
    let val = |c: u8| {
        if c.is_ascii_digit() {
            u32::from(c - b'0')
        } else {
            u32::from(c - b'A' + 10)
        }
    };
    let sum: u32 = body14
        .bytes()
        .enumerate()
        .map(|(i, c)| {
            let n = val(c) * if i % 2 == 0 { 1 } else { 2 };
            n / 36 + n % 36
        })
        .sum();
    let check = (36 - sum % 36) % 36;
    let ch = if check < 10 {
        (b'0' + check as u8) as char
    } else {
        (b'A' + (check - 10) as u8) as char
    };
    format!("{body14}{ch}")
}

fn arb_gstin() -> impl Strategy<Value = String> {
    (
        prop::sample::select(
            GST_STATES
                .iter()
                .map(|(c, _)| c.to_string())
                .collect::<Vec<_>>(),
        ),
        "[A-Z]{5}",
        "[0-9]{4}",
        "[A-Z]",
        "[1-9A-Z]",
    )
        .prop_map(|(state, a, d, l, entity)| {
            with_check_digit(&format!("{state}{a}{d}{l}{entity}Z"))
        })
}

#[test]
fn known_gstin_pan_tan_cin() {
    assert_eq!(
        check_identity("IN", "GSTIN", " 06 aaacm5586c1zl "),
        Ok("06AAACM5586C1ZL".to_string())
    );
    assert_eq!(
        check_identity("IN", "GSTIN", "06AAACM5586C1ZA"),
        Err("gstin_invalid")
    );
    assert_eq!(
        check_identity("GB", "GSTIN", "06AAACM5586C1ZL"),
        Err("gstin_requires_india")
    );
    assert_eq!(
        check_identity("IN", "pan", "aaacm5586c"),
        Ok("AAACM5586C".into())
    );
    assert_eq!(
        check_identity("IN", "PAN", "AAAXM5586C"),
        Err("pan_invalid")
    );
    assert_eq!(
        check_identity("IN", "TAN", "PNEA12345B"),
        Ok("PNEA12345B".into())
    );
    assert_eq!(
        check_identity("IN", "CIN", "U74999MH2010PTC123456"),
        Ok("U74999MH2010PTC123456".into())
    );
    assert_eq!(
        check_identity("GB", "VAT", "gb 123 4567 89"),
        Ok("GB123456789".into())
    );
    assert_eq!(
        check_identity("GB", "VAT", "!"),
        Err("identity_value_invalid")
    );
    assert_eq!(
        check_identity("GB", "PAN", "AAACM5586C"),
        Err("identity_type_requires_india")
    );
    assert_eq!(
        check_identity("IN", "GSTIN", "   "),
        Err("identity_value_empty")
    );
}

#[test]
fn region_text_resolves_to_a_state() {
    assert_eq!(state_code_for_region("Maharashtra"), Some("27"));
    assert_eq!(state_code_for_region("  maharashtra  "), Some("27"));
    assert_eq!(state_code_for_region("MH"), Some("27"));
    assert_eq!(state_code_for_region("27 - Maharashtra"), Some("27"));
    assert_eq!(state_code_for_region("27 - Karnataka"), None);
    assert_eq!(state_code_for_region("12 Park Street"), None);
    assert_eq!(state_code_for_region("Orissa"), Some("21"));
    assert_eq!(state_code_for_region("Jammu & Kashmir"), Some("01"));
    assert_eq!(state_code_for_region("Greater Pune area"), None);
    assert_eq!(state_code_for_region(""), None);
}

#[test]
fn warnings_flag_mismatch_and_missing_gstin() {
    let gstin = "27AAPFU0939F1ZV".to_string();
    let mut f = PartyFacts {
        tax_treatment: Some("REGISTERED".into()),
        identities: vec![("IN".into(), "GSTIN".into(), gstin.clone())],
        addresses: vec![("a1".into(), "IN".into(), Some("Karnataka".into()))],
    };
    // The sample GSTIN must itself be valid for the mismatch test to mean anything.
    assert!(valid_gstin(&gstin), "fixture GSTIN is valid");
    let w = warnings(&f);
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].code, "state_mismatch");
    assert_eq!(w[0].address_id.as_deref(), Some("a1"));
    f.addresses[0].2 = Some("Maharashtra".into());
    assert!(warnings(&f).is_empty());
    f.identities.clear();
    assert_eq!(warnings(&f)[0].code, "missing_gstin");
    f.tax_treatment = Some("UNREGISTERED".into());
    assert!(warnings(&f).is_empty());
}

#[test]
fn credit_limit_is_exact() {
    assert_eq!(parse_credit_limit("1000").unwrap().to_string(), "1000");
    assert_eq!(parse_credit_limit("0.0001").unwrap().to_string(), "0.0001");
    assert!(parse_credit_limit("-1").is_err());
    assert!(parse_credit_limit("1.00001").is_err());
    assert!(parse_credit_limit("1e3").is_err());
    assert!(parse_credit_limit("").is_err());
    assert!(parse_credit_limit(".5").is_err());
    assert!(parse_credit_limit("1.").is_err());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    // P3: validate_identity accepts a GSTIN exactly when valid_gstin does,
    // and normalization is idempotent and ignores case and whitespace.
    #[test]
    fn p3_gstin_accepted_exactly_when_valid(s in "[0-9A-Za-z ]{0,20}") {
        let normalized = normalize_identity_value(&s);
        let verdict = check_identity("IN", "GSTIN", &s);
        if normalized.is_empty() {
            prop_assert_eq!(verdict, Err("identity_value_empty"));
        } else {
            prop_assert_eq!(verdict.is_ok(), valid_gstin(&normalized));
        }
        prop_assert_eq!(normalize_identity_value(&normalized), normalized);
    }

    #[test]
    fn p3_every_generated_gstin_is_accepted_in_any_case(g in arb_gstin()) {
        prop_assert!(valid_gstin(&g), "{}", g);
        let spaced = format!(" {} {} ", g[..4].to_lowercase(), &g[4..]);
        prop_assert_eq!(check_identity("IN", "GSTIN", &spaced), Ok(g));
    }

    // P4: a valid GSTIN yields its state's name; the mismatch flag is set
    // iff an Indian address names a different recognised state.
    #[test]
    fn p4_state_derivation_and_mismatch(g in arb_gstin(), region_idx in 0usize..GST_STATES.len()) {
        let (code, _pan) = gstin_parts(&g).expect("valid");
        prop_assert_eq!(state_name(code), state_name(&g[..2]));
        let (region_code, region_name) = GST_STATES[region_idx];
        let facts = PartyFacts {
            tax_treatment: None,
            identities: vec![("IN".into(), "GSTIN".into(), g.clone())],
            addresses: vec![("a".into(), "IN".into(), Some(region_name.to_string()))],
        };
        let flagged = warnings(&facts).iter().any(|w| w.code == "state_mismatch");
        let resolved = state_code_for_region(region_name).expect("a state's own name resolves");
        let same = resolved == code || (matches!(resolved, "25" | "26") && matches!(code, "25" | "26"));
        prop_assert_eq!(flagged, !same, "gstin state {} vs region {} ({})", code, region_code, region_name);
        // A non-Indian address is never flagged.
        let abroad = PartyFacts {
            addresses: vec![("a".into(), "US".into(), Some(region_name.to_string()))],
            ..facts
        };
        prop_assert!(warnings(&abroad).is_empty());
    }

    // P5: a credit limit parses exactly when it is a non-negative decimal
    // with at most four fractional digits, and keeps its value exactly.
    #[test]
    fn p5_credit_limit_round_trips_exactly(int in "[0-9]{1,18}", frac in proptest::option::of("[0-9]{1,4}")) {
        let text = match &frac { Some(f) => format!("{int}.{f}"), None => int.clone() };
        let d = parse_credit_limit(&text).expect("valid");
        prop_assert_eq!(d, Decimal::from_str(&text).unwrap());
        prop_assert!(d >= Decimal::ZERO);
        prop_assert!(d.scale() <= 4);
    }

    #[test]
    fn p5_a_fifth_fractional_digit_or_a_sign_is_rejected(int in "[0-9]{1,10}", frac in "[0-9]{5,8}") {
        let too_precise = format!("{int}.{frac}");
        prop_assert!(parse_credit_limit(&too_precise).is_err());
        let negative = format!("-{int}");
        prop_assert!(parse_credit_limit(&negative).is_err());
    }
}
