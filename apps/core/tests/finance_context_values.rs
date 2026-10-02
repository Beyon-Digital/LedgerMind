//! P04 unit/property tests for the exact value types.
//!
//! The module is `#[path]`-included (the controller adds `pub mod finance;`
//! to lib.rs at integration — see proposals/P04/registration.md), so these
//! tests run against the real sources with zero wiring.
//!
//! Coverage (contract `precision-and-rounding.md`):
//! - construction exactness: scale over-flow rejected, never rounded;
//! - magnitude bounds per column type;
//! - checked arithmetic: no overflow of the Decimal representation, no
//!   parse-to-zero, no silent fallback;
//! - conversion records rate/direction/rounding-mode/residual;
//! - digest stability + membership semantics for dimension sets;
//! - period state machine legality + half-open date coverage.

// `pub use` re-exports and DB service fns are unused inside this test
// binary — the module compiles as a private include here, not a library API.
#[allow(dead_code, unused_imports)]
#[path = "../src/finance/context/mod.rs"]
mod context;

use context::calendar::PeriodState;
use context::digest::{canonical_set_digest, MemberSpec};
use context::error::{ContextError, ValueError};
use context::values::*;
use proptest::prelude::*;
use rust_decimal::Decimal;
use std::str::FromStr;

fn config() -> ProptestConfig {
    ProptestConfig::with_cases(256)
}

fn usd() -> CurrencyCode {
    CurrencyCode::parse("USD").unwrap()
}
fn eur() -> CurrencyCode {
    CurrencyCode::parse("EUR").unwrap()
}
fn jpy() -> CurrencyCode {
    CurrencyCode::parse("JPY").unwrap()
}

fn dec(raw: &str) -> Decimal {
    Decimal::from_str(raw).unwrap()
}

// ---------------------------------------------------------------------------
// CurrencyCode
// ---------------------------------------------------------------------------

#[test]
fn currency_parse_accepts_only_iso_alpha3() {
    assert!(CurrencyCode::parse("USD").is_ok());
    assert!(CurrencyCode::parse("usd").is_err()); // lowercase rejected
    assert!(CurrencyCode::parse("US").is_err());
    assert!(CurrencyCode::parse("USDT").is_err());
    assert!(CurrencyCode::parse("U1D").is_err());
    assert!(CurrencyCode::parse("").is_err());
    assert!(CurrencyCode::parse(" USD ").is_ok()); // trimmed
}

#[test]
fn currency_parse_error_is_invalid_currency_vocab() {
    let err = CurrencyCode::parse("us$").unwrap_err();
    assert!(matches!(err, ValueError::InvalidCurrency { .. }));
    assert_eq!(err.vocab_code(), Some("INVALID_CURRENCY"));
}

#[test]
fn unsupported_currency_is_feature_unavailable_never_guessed() {
    // ZZZ is well-formed but not in the approved table.
    let zzz = CurrencyCode::parse("ZZZ").unwrap();
    let err = zzz.metadata().unwrap_err();
    assert!(matches!(err, ValueError::UnsupportedCurrency { .. }));
    assert_eq!(err.vocab_code(), Some("FEATURE_UNAVAILABLE"));
    // The default provisioning currency IS configured.
    assert_eq!(DEFAULT_FUNCTIONAL_CURRENCY.minor_units(), Ok(2));
    assert_eq!(jpy().minor_units(), Ok(0));
    assert_eq!(CurrencyCode::parse("BHD").unwrap().minor_units(), Ok(3));
}

// ---------------------------------------------------------------------------
// Money construction
// ---------------------------------------------------------------------------

#[test]
fn money_rejects_excess_scale_rather_than_rounding() {
    // 5th decimal digit carries information → rejected, not truncated.
    let err = Money::parse("1.00001", usd()).unwrap_err();
    assert!(matches!(
        err,
        ValueError::ScaleExceeded { max_scale: 4, .. }
    ));
    // Trailing zeros beyond scale are exactly representable → accepted.
    assert_eq!(
        Money::parse("1.23000", usd()).unwrap().amount(),
        dec("1.23")
    );
}

#[test]
fn money_rejects_unsupported_magnitude() {
    // NUMERIC(28,4): 24 integer digits is the ceiling — 1e24 is rejected.
    assert!(Money::parse("999999999999999999999999.9999", usd()).is_ok());
    let err = Money::parse("1000000000000000000000000", usd()).unwrap_err();
    assert!(matches!(err, ValueError::MagnitudeOverflow { .. }));
}

#[test]
fn money_never_parses_to_zero() {
    for bad in ["", "abc", "1.2.3", "--1", "1e", "NaN", "inf", "0x10"] {
        assert!(Money::parse(bad, usd()).is_err(), "{bad}");
    }
    // Exponent-notation strings DO parse via Decimal — but must stay exact.
    assert!(Money::parse("1e3", usd()).is_ok());
}

#[test]
fn money_arithmetic_requires_same_currency() {
    let a = Money::parse("1.00", usd()).unwrap();
    let b = Money::parse("1.00", eur()).unwrap();
    assert!(matches!(
        a.checked_add(&b),
        Err(ValueError::CurrencyMismatch)
    ));
    assert!(matches!(
        a.checked_sub(&b),
        Err(ValueError::CurrencyMismatch)
    ));
    assert!(matches!(a.cmp_same(&b), Err(ValueError::CurrencyMismatch)));
}

#[test]
fn money_minor_units_boundary_exact_or_rejected() {
    assert_eq!(
        Money::parse("123.45", usd()).unwrap().to_minor_units(),
        Ok(12345)
    );
    // JPY has 0 minor units: 12.00 JPY → 12 exactly.
    assert_eq!(
        Money::parse("12.00", jpy()).unwrap().to_minor_units(),
        Ok(12)
    );
    // −1.5 JPY has a fractional minor unit — rejected.
    assert!(matches!(
        Money::parse("-1.5", jpy()).unwrap().to_minor_units(),
        Err(ValueError::InexactConversion { .. })
    ));
    // 12.50 JPY has a fractional minor unit — rejected, never truncated.
    assert!(matches!(
        Money::parse("12.5", jpy()).unwrap().to_minor_units(),
        Err(ValueError::InexactConversion { .. })
    ));
    // 4dp money in a 2-minor-unit currency with nonzero sub-minor digits.
    assert!(matches!(
        Money::parse("0.001", usd()).unwrap().to_minor_units(),
        Err(ValueError::InexactConversion { .. })
    ));
    assert_eq!(Money::parse("0.01", usd()).unwrap().to_minor_units(), Ok(1));
}

#[test]
fn money_convert_records_provenance_and_residual() {
    let source = Money::parse("100.0001", usd()).unwrap();
    let rate = FxRate::parse(
        "83.123456789012",
        usd(),
        CurrencyCode::parse("INR").unwrap(),
    )
    .unwrap();
    let conv = source.convert(&rate).unwrap();
    assert_eq!(conv.direction, ConversionDirection::BaseToQuote);
    assert_eq!(conv.rounding_mode, RoundingMode::HalfEven);
    assert_eq!(conv.source_amount, dec("100.0001"));
    assert_eq!(conv.source_currency, usd());
    // exact = 8312.34578008... → rounded to 4dp HALF_EVEN.
    let exact = dec("100.0001") * dec("83.123456789012");
    let expected = exact.round_dp(4);
    assert_eq!(conv.functional_amount, expected);
    assert_eq!(conv.rounding_residual, exact - expected);
    assert!(conv.rounding_residual.abs() <= dec("0.00005"));
}

#[test]
fn money_convert_rejects_wrong_base_and_zero_rate() {
    let m = Money::parse("10", usd()).unwrap();
    let wrong_base = FxRate::new(dec("1.1"), eur(), usd()).unwrap();
    assert!(matches!(
        m.convert(&wrong_base),
        Err(ValueError::CurrencyMismatch)
    ));
    let zero = FxRate::new(Decimal::ZERO, usd(), eur()).unwrap();
    assert!(matches!(
        m.convert(&zero),
        Err(ValueError::InexactConversion { .. })
    ));
}

#[test]
fn money_serde_is_string_encoded_exact() {
    let m = Money::parse("12.3400", usd()).unwrap();
    let v = serde_json::to_value(m).unwrap();
    assert_eq!(v["amount"], serde_json::json!("12.3400"));
    assert_eq!(v["currency"], serde_json::json!("USD"));
    let back: Money = serde_json::from_value(v).unwrap();
    assert_eq!(back, m);
    // A JSON number (float) is NOT accepted — string-only wire form.
    assert!(serde_json::from_value::<Money>(serde_json::json!({
        "amount": 12.34f64,
        "currency": "USD"
    }))
    .is_err());
}

// ---------------------------------------------------------------------------
// FxRate
// ---------------------------------------------------------------------------

#[test]
fn fxrate_bounds_direction_and_identity() {
    // Scale 12 — 13 fractional digits carries information beyond the bound.
    assert!(FxRate::new(dec("1.0000000000001"), usd(), eur()).is_err());
    assert!(FxRate::new(dec("1.000000000001"), usd(), eur()).is_ok());
    // Conversion bound < 1e4 (storage column is wider; conversion proof needs this).
    assert!(FxRate::new(dec("9999.999999999999"), usd(), eur()).is_ok());
    assert!(FxRate::new(dec("10000"), usd(), eur()).is_err());
    // Negative and identity-mismatch rejected.
    assert!(FxRate::new(dec("-1"), usd(), eur()).is_err());
    assert!(FxRate::new(dec("1.5"), usd(), usd()).is_err());
    assert_eq!(FxRate::identity(usd()).value(), Decimal::ONE);
    // Inverse is exact or rejected — 1/3 isn't representable at scale 12.
    let third = FxRate::new(dec("3"), usd(), eur()).unwrap();
    assert!(third.inverse().is_err());
    let half = FxRate::new(dec("0.5"), usd(), eur()).unwrap();
    assert_eq!(half.inverse().unwrap().value(), dec("2"));
}

// ---------------------------------------------------------------------------
// Quantity / UnitPrice / Percentage
// ---------------------------------------------------------------------------

#[test]
fn quantity_unitprice_percentage_bounds() {
    assert!(Quantity::new(dec("0.123456789")).is_err()); // >8dp
    assert!(Quantity::parse("99999999999999999999.99999999").is_ok());
    assert!(Quantity::parse("1e20").is_err());
    assert!(UnitPrice::new(dec("0.123456789"), usd()).is_err());
    assert!(UnitPrice::parse("1e20", usd()).is_err());
    assert!(Percentage::new(dec("0.0000001")).is_err()); // >6dp
    assert!(Percentage::parse("999.999999").is_ok());
    assert!(Percentage::parse("1000").is_err());
}

#[test]
fn extended_amount_rounds_half_even_with_residual() {
    // 3 × 0.0005 = 0.0015 → 0.0016? HALF_EVEN on exact .0015 at 4dp:
    // candidates 0.0015→0.0016? tie digit: .0015 exactly → round to even 4th
    // digit: 0.0016 (6 even? 0.0015 → 4th dp is 5, tie → even is 2? Let's
    // compute: 0.0015 = 0.0015|0 nothing past — rounding 0.0015 to 4dp is
    // already 4dp → exact. Use 0.12345 → rounds to 0.1234 (4 even? tie →
    // last kept digit 4 is even → stays).
    let price = UnitPrice::parse("0.12345", usd()).unwrap();
    let q = Quantity::new(dec("1")).unwrap();
    let r = price.extended(&q).unwrap();
    assert_eq!(r.amount.amount(), dec("0.1234")); // tie → even down
    assert_eq!(r.residual, dec("0.00005"));
    // Up-tie: 0.12355 → 0.1236 (5→6 even).
    let price2 = UnitPrice::parse("0.12355", usd()).unwrap();
    let r2 = price2.extended(&q).unwrap();
    assert_eq!(r2.amount.amount(), dec("0.1236"));
    assert_eq!(r2.residual, dec("-0.00005"));
}

#[test]
fn percentage_of_money_half_even() {
    let m = Money::parse("100", usd()).unwrap();
    let pct = Percentage::parse("7.5").unwrap();
    let r = pct.of(&m).unwrap();
    assert_eq!(r.amount, Money::parse("7.5000", usd()).unwrap());
    assert_eq!(r.residual, Decimal::ZERO);
}

// ---------------------------------------------------------------------------
// Property tests — the "no float / no silent overflow" contract
// ---------------------------------------------------------------------------

/// Bounded decimal strategy: |value| < 10^int_digits, up to `frac_digits` dp.
fn bounded_decimal(int_digits: u32, frac_digits: u32) -> impl Strategy<Value = Decimal> {
    let scale = 10i128.pow(frac_digits);
    let limit = 10i128.pow(int_digits) * scale; // exclusive upper mantissa
    (0i128..limit, proptest::bool::ANY).prop_map(move |(m, neg)| {
        let v = Decimal::from_i128_with_scale(m, frac_digits);
        if neg {
            -v
        } else {
            v
        }
    })
}

proptest! {
    #![proptest_config(config())]

    // Property: checked_add/sub succeed exactly when the result stays in
    // the money bound — out-of-bounds results are typed errors, never
    // wrapped or silently clamped; negation is total (|v| < 1e24 ⇒ |−v| < 1e24).
    // Validates: "checked arithmetic can't overflow its Decimal representation".
    #[test]
    fn money_checked_arithmetic_exact_or_typed_error(
        a in bounded_decimal(24, 4),
        b in bounded_decimal(24, 4),
    ) {
        let bound = Decimal::from(10u128.pow(24));
        let ma = Money::new(a, usd()).unwrap();
        let mb = Money::new(b, usd()).unwrap();
        match ma.checked_add(&mb) {
            Ok(sum) => prop_assert_eq!(sum.amount(), a + b),
            Err(ValueError::MagnitudeOverflow { .. }) => {
                prop_assert!((a + b).abs() >= bound)
            }
            Err(e) => prop_assert!(false, "unexpected {e:?}"),
        }
        match ma.checked_sub(&mb) {
            Ok(diff) => prop_assert_eq!(diff.amount(), a - b),
            Err(ValueError::MagnitudeOverflow { .. }) => {
                prop_assert!((a - b).abs() >= bound)
            }
            Err(e) => prop_assert!(false, "unexpected {e:?}"),
        }
        prop_assert_eq!(ma.checked_neg().unwrap().amount(), -a);
    }

    // Property: the Decimal multiply in convert can never overflow its
    // representation (|amount·rate| < 1e24·1e4 = 1e28 < MAX) — the only
    // possible failure is the typed money-bound rejection, and success is
    // exact (functional + residual == exact product).
    #[test]
    fn convert_exact_or_typed_bound_error(
        amount in bounded_decimal(24, 4),
        rate_v in bounded_decimal(4, 12),
    ) {
        let rate = match FxRate::new(rate_v, usd(), eur()) {
            Ok(r) => r,
            Err(_) => return Ok(()), // negative rejected — skip
        };
        if rate.value().is_zero() {
            return Ok(());
        }
        let m = Money::new(amount, usd()).unwrap();
        let exact = amount * rate.value();
        match m.convert(&rate) {
            Ok(conv) => {
                prop_assert!(exact.abs() < Decimal::from(10u128.pow(24)));
                prop_assert_eq!(conv.functional_amount + conv.rounding_residual, exact);
                prop_assert!(conv.rounding_residual.abs() <= dec("0.00005"));
                prop_assert_eq!(conv.functional_currency, eur());
            }
            // The converted amount itself can't fit NUMERIC(28,4) — a
            // domain rejection, not an arithmetic fault.
            Err(ValueError::MagnitudeOverflow { .. }) => {
                prop_assert!(exact.abs() >= Decimal::from(10u128.pow(24)))
            }
            Err(e) => prop_assert!(false, "unexpected error {e:?}"),
        }
    }

    // Property: extended() either returns an in-bound Money + exact
    // residual accounting, or fails ONLY as ArithmeticOverflow /
    // MagnitudeOverflow — never a silently wrapped or truncated value.
    #[test]
    fn extended_is_exact_or_typed_error(
        q in bounded_decimal(20, 8),
        p in bounded_decimal(20, 8),
    ) {
        let qty = Quantity::new(q).unwrap();
        let price = UnitPrice::new(p, usd()).unwrap();
        match price.extended(&qty) {
            Ok(r) => {
                let exact = q * p;
                prop_assert_eq!(r.amount.amount() + r.residual, exact);
                prop_assert!(r.residual.abs() <= dec("0.00005"));
            }
            Err(ValueError::ArithmeticOverflow)
            | Err(ValueError::MagnitudeOverflow { .. }) => {}
            Err(e) => prop_assert!(false, "unexpected error {e:?}"),
        }
    }

    // Property: construction rejects exactly the values that cannot be
    // represented exactly — accepted ⟺ round_dp(scale) == value AND
    // |v| < bound.
    #[test]
    fn money_construction_exactness_gate(
        mantissa in -7922816251426433759354395i128..7922816251426433759354395i128,
        scale in 0u32..=28u32,
    ) {
        let v = Decimal::from_i128_with_scale(mantissa, scale);
        let ok = Money::new(v, usd()).is_ok();
        let representable = v.round_dp(4) == v && v.abs() < Decimal::from(10u128.pow(24));
        prop_assert_eq!(ok, representable, "value {:?} scale {:?}", v, scale);
    }

    // Property: minor-unit conversion is exact-or-error — success iff the
    // amount is integral in minor units for the currency's exponent.
    #[test]
    fn minor_units_exact_or_rejected(a in bounded_decimal(12, 4)) {
        let m = Money::new(a, usd()).unwrap();
        let scaled = a * Decimal::from(100u32);
        match m.to_minor_units() {
            Ok(units) => prop_assert_eq!(Decimal::from(units), scaled),
            Err(ValueError::InexactConversion { .. }) => {
                prop_assert_ne!(scaled.fract(), Decimal::ZERO)
            }
            Err(e) => prop_assert!(false, "unexpected {e:?}"),
        }
    }

    // Property: canonical set digest is order-insensitive and pure
    // membership — a permutation of the same members yields the same set;
    // any membership change yields a different one.
    #[test]
    fn digest_is_pure_membership(
        dims in proptest::collection::vec("[A-Z]{3}", 1..8),
        vals in proptest::collection::vec("[A-Z]{3}", 1..8),
        rev in proptest::bool::ANY,
    ) {
        let len = dims.len().min(vals.len());
        let mut members: Vec<MemberSpec> = dims[..len]
            .iter()
            .zip(vals[..len].iter())
            .map(|(d, v)| MemberSpec {
                dimension_code: d.clone(),
                value_code: v.clone(),
            })
            .collect();
        let d1 = canonical_set_digest(&members);
        if rev {
            members.reverse();
            prop_assert_eq!(canonical_set_digest(&members), d1.clone());
        }
        if let Some(first) = members.first().cloned() {
            let mut changed = members.clone();
            changed[0] = MemberSpec {
                dimension_code: first.dimension_code,
                value_code: "ZZZZ".to_string(),
            };
            // Only assert difference when the change is real.
            if members[0].value_code != "ZZZZ" {
                prop_assert_ne!(canonical_set_digest(&changed), d1.clone());
            }
        }
        // Format: 64 lowercase hex.
        prop_assert_eq!(d1.len(), 64);
        prop_assert!(d1.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    // Property: AccountingDate is strict ISO and half-open coverage is
    // exactly `start <= d < end`.
    #[test]
    fn accounting_date_strict_and_half_open(
        y in 1970i32..2100i32,
        m in 1u32..=12u32,
        d in 1u32..=28u32,
        off_start in -40i64..40i64,
    ) {
        let start = AccountingDate::from_ymd(y, m, d).unwrap();
        let end = AccountingDate::from_naive(start.naive() + chrono::Duration::days(30));
        let probe = AccountingDate::from_naive(start.naive() + chrono::Duration::days(off_start));
        let inside = probe.is_within(&start, &end);
        prop_assert_eq!(inside, (0..30).contains(&off_start));
        prop_assert!(!start.is_within(&start, &start)); // empty interval
        prop_assert!(start.is_within(&start, &end));
        prop_assert!(!end.is_within(&start, &end)); // end excluded
    }
}

#[test]
fn accounting_date_parse_rejects_non_iso() {
    assert!(AccountingDate::parse("2026-01-31").is_ok());
    assert!(AccountingDate::parse("01/31/2026").is_err());
    assert!(AccountingDate::parse("2026-13-01").is_err());
    assert!(AccountingDate::parse("2026-02-30").is_err());
    assert!(AccountingDate::parse("").is_err());
}

// ---------------------------------------------------------------------------
// Period state machine (pure transition legality — DB paths tested in
// tests-container)
// ---------------------------------------------------------------------------

#[test]
fn period_state_machine_legality() {
    use PeriodState::*;
    let forward = [
        (Open, SoftClosed, true),
        (SoftClosed, Closed, true),
        (Closed, Locked, true),
        (Closed, Open, false), // privileged path only
        (Open, Closed, false), // must pass through SOFT_CLOSED
        (Locked, Open, false),
        (Locked, SoftClosed, false),
        (Open, Open, false),
        (SoftClosed, Open, false),
    ];
    for (from, to, legal) in forward {
        assert_eq!(from.is_forward_transition(to), legal, "{from:?} → {to:?}");
    }
    assert!(Open.accepts_posting());
    assert!(!SoftClosed.accepts_posting());
    assert!(!Closed.accepts_posting());
    assert!(!Locked.accepts_posting());
}

#[test]
fn locked_vocab_is_wired() {
    // ContextError::code must come from the locked vocabulary only.
    for c in [
        ContextError::not_found("t", uuid::Uuid::nil()),
        ContextError::version_conflict("t", uuid::Uuid::nil(), 1),
        ContextError::period_not_open(uuid::Uuid::nil(), "CLOSED"),
        ContextError::period_locked(uuid::Uuid::nil()),
        ContextError::illegal_transition("A", "B"),
        ContextError::feature_unavailable("X"),
        ContextError::secondary_books_disabled(),
        ContextError::fx_disabled(),
        ContextError::invalid_currency("xx"),
        ContextError::unsupported_currency("ZZZ"),
        ContextError::primary_already_active(uuid::Uuid::nil()),
        ContextError::overlapping_period("fiscal_period", "pid"),
        ContextError::currency_immutable(uuid::Uuid::nil()),
        ContextError::retryable("x"),
    ] {
        assert!(
            context::error::VOCAB.contains(&c.code()),
            "code {} not in locked vocabulary",
            c.code()
        );
        assert!(!c.reason().is_empty());
        assert!(!c.next_action().is_empty());
    }
}
