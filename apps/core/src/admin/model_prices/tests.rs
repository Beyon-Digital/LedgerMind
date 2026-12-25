//! Pure rules of per-model prices. Database behaviour (append-only trigger,
//! routes, audit) is in `tests-container/tests/admin_ai_models.rs`.

use super::*;
use proptest::prelude::*;

fn d(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

/// A rate in millionths of a credit.
fn micro(units: i64) -> Decimal {
    Decimal::new(units, 6)
}

fn at(secs: i64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(1_800_000_000 + secs, 0).unwrap()
}

fn unpriced() -> Rates {
    Rates::UNPRICED
}

fn provider(input: &str, output: &str, multiplier: &str) -> Rates {
    Rates {
        input_per_1k: Some(d(input)),
        output_per_1k: Some(d(output)),
        multiplier: d(multiplier),
    }
}

fn row(n: u128, effective: i64, created: i64, input: Decimal, output: Decimal) -> PriceRow {
    PriceRow {
        id: Uuid::from_u128(n),
        model_ref: Uuid::nil(),
        provider_code: "acme".into(),
        model_id: "m".into(),
        rates: PriceRates {
            input,
            output,
            cached_input: None,
        },
        cost: None,
        effective_at: at(effective),
        reason: "test".into(),
        set_by: "op".into(),
        confirmed_large_change: false,
        created_at: at(created),
    }
}

fn request(input: Decimal, output: Decimal, cached: Option<Decimal>) -> PriceRequest {
    PriceRequest {
        rates: PriceRates {
            input,
            output,
            cached_input: cached,
        },
        cost: None,
        effective_at: None,
        reason: "test".into(),
        confirm_large_change: false,
    }
}

#[test]
fn the_guard_sits_exactly_at_half() {
    for (old, new, held) in [
        ("2", "3", false),
        ("2", "3.000001", true),
        ("2", "1", false),
        ("2", "0.999999", true),
        ("2", "2", false),
        ("0", "0.000001", true),
        ("0.000001", "0.000002", true),
    ] {
        assert_eq!(moves_more_than_half(d(old), d(new)), held, "{old} -> {new}");
    }
}

#[test]
fn a_held_change_names_each_rate_with_old_and_new() {
    let history = [row(1, 0, 0, d("2"), d("6"))];
    let refusal = decide(
        &history,
        &unpriced(),
        &request(d("4"), d("6"), None),
        at(10),
    )
    .unwrap_err();
    // The cached rate follows the input rate when neither price sets one.
    assert_eq!(
        refusal,
        Refusal::NeedsConfirmation {
            source: BaselineSource::Model,
            changes: vec![
                Change {
                    rate: RATE_INPUT,
                    old: d("2"),
                    new: d("4")
                },
                Change {
                    rate: RATE_CACHED,
                    old: d("2"),
                    new: d("4")
                },
            ],
        }
    );
}

#[test]
fn the_first_price_is_compared_with_the_provider_rates_times_the_multiplier() {
    // 1 * 2 = 2 credits in force: 3 is exactly +50%, 3.1 is more.
    let rates = provider("1", "1", "2");
    assert!(decide(&[], &rates, &request(d("3"), d("2"), None), at(0)).is_ok());
    assert!(matches!(
        decide(&[], &rates, &request(d("3.1"), d("2"), None), at(0)),
        Err(Refusal::NeedsConfirmation {
            source: BaselineSource::Provider,
            ..
        })
    ));
    // Nothing in force: nothing to confirm.
    assert!(decide(&[], &unpriced(), &request(d("900"), d("2"), None), at(0)).is_ok());
}

#[test]
fn a_scheduled_change_is_compared_with_the_price_in_force_then() {
    let history = [
        row(1, 0, 0, d("2"), d("2")),
        row(2, 1_000, 0, d("10"), d("10")),
    ];
    let mut later = request(d("10"), d("10"), None);
    later.effective_at = Some(at(2_000));
    assert!(decide(&history, &unpriced(), &later, at(10)).is_ok());
    later.effective_at = Some(at(500));
    assert!(decide(&history, &unpriced(), &later, at(10)).is_err());
}

#[test]
fn the_past_is_refused_beyond_the_grace() {
    let now = at(1_000);
    let mut asked = request(d("1"), d("1"), None);
    asked.effective_at = Some(at(1_000 - PAST_GRACE_SECS));
    // Inside the grace the price takes effect now, never earlier.
    assert_eq!(
        decide(&[], &unpriced(), &asked, now).unwrap().effective_at,
        now
    );
    asked.effective_at = Some(at(1_000 - PAST_GRACE_SECS - 1));
    assert!(matches!(
        decide(&[], &unpriced(), &asked, now),
        Err(Refusal::InPast { .. })
    ));
}

#[test]
fn typed_rates_are_refused_by_name() {
    let code = |error: AdminError| match error {
        AdminError::Refused { code, .. } => code,
        AdminError::Invalid(_) => "INVALID",
        other => panic!("unexpected {other}"),
    };
    for raw in ["0", "0.000000", "-1", " -0.5 "] {
        assert_eq!(
            code(positive_rate(RATE_INPUT, raw).unwrap_err()),
            CODE_NOT_POSITIVE
        );
    }
    for raw in ["", "abc", "1e3", "0.0000001", "1000001"] {
        assert_eq!(code(positive_rate(RATE_INPUT, raw).unwrap_err()), "INVALID");
    }
    assert_eq!(
        positive_rate(RATE_INPUT, "0.000001").unwrap(),
        d("0.000001")
    );
}

#[test]
fn a_rate_or_cost_sent_as_a_number_is_not_accepted() {
    let body = r#"{"input_credits_per_1k":2.5,"output_credits_per_1k":"6","reason":"x"}"#;
    assert!(serde_json::from_str::<SetPrice>(body).is_err());
    let body = r#"{"input_credits_per_1k":"2.5","output_credits_per_1k":"6","reason":"x",
                   "cost":{"currency":"USD","input_per_1k":0.1}}"#;
    assert!(serde_json::from_str::<SetPrice>(body).is_err());
}

#[test]
fn a_cost_needs_a_currency_and_an_amount() {
    let cost = |currency: &str, input: Option<&str>| CostBody {
        currency: currency.into(),
        input_per_1k: input.map(str::to_string),
        output_per_1k: None,
        cached_input_per_1k: None,
    };
    assert!(parse_cost(Some(&cost("USD", None))).is_err());
    assert!(parse_cost(Some(&cost("usd", Some("0.1")))).is_err());
    assert!(parse_cost(Some(&cost("USD", Some("-0.1")))).is_err());
    let parsed = parse_cost(Some(&cost("USD", Some("0.0025"))))
        .unwrap()
        .unwrap();
    assert_eq!(parsed.input, Some(d("0.0025")));
    assert_eq!(parse_cost(None).unwrap(), None);
}

/// The history after `asked`, as the `POST` handler writes it: the same rows
/// followed by exactly one new one, or the refusal. (That the table itself
/// refuses updates and deletes is proved against Postgres.)
fn append(
    history: &[PriceRow],
    asked: &PriceRequest,
    now: DateTime<Utc>,
    id: u128,
) -> Result<Vec<PriceRow>, Refusal> {
    let accepted = decide(history, &unpriced(), asked, now)?;
    let mut next = history.to_vec();
    next.push(PriceRow {
        id: Uuid::from_u128(id),
        rates: asked.rates,
        effective_at: accepted.effective_at,
        confirmed_large_change: accepted.confirmed_large_change,
        created_at: now,
        ..row(id, 0, 0, Decimal::ONE, Decimal::ONE)
    });
    Ok(next)
}

/// One requested price: rates in millionths (zero and negative included), when
/// it takes effect relative to now, and whether it confirms a large change.
type Step = (i64, i64, Option<i64>, Option<i64>, bool, i64);

fn steps() -> impl Strategy<Value = Vec<Step>> {
    prop::collection::vec(
        (
            -2_i64..4_000_000,
            -2_i64..4_000_000,
            prop::option::of(-2_i64..4_000_000),
            prop::option::of(-300_i64..5_000),
            any::<bool>(),
            0_i64..600,
        ),
        1..12,
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Property 2: a price change is held exactly when some rate moves by more
    /// than 50% and the request does not confirm it; a move of exactly 50% is
    /// accepted; a confirmed change is always accepted.
    /// Validates: Requirements 2.6
    #[test]
    fn property_2_large_changes_are_held_until_confirmed(
        old in (1_i64..2_000_000, 1_i64..2_000_000),
        new in (1_i64..4_000_000, 1_i64..4_000_000),
        cached in prop::option::of(1_i64..4_000_000),
        half in 1_i64..1_000_000,
    ) {
        let history = [row(1, 0, 0, micro(old.0), micro(old.1))];
        let now = at(10);
        // In integers: |new - old| * 2 > old.
        let far = |old: i64, new: i64| (new - old).abs() * 2 > old;
        let cached_new = cached.unwrap_or(new.0);
        let expect_held = far(old.0, new.0) || far(old.1, new.1) || far(old.0, cached_new);

        let mut asked = request(micro(new.0), micro(new.1), cached.map(micro));
        let outcome = decide(&history, &unpriced(), &asked, now);
        prop_assert_eq!(
            matches!(outcome, Err(Refusal::NeedsConfirmation { .. })),
            expect_held
        );
        prop_assert_eq!(outcome.is_ok(), !expect_held);

        asked.confirm_large_change = true;
        let confirmed = decide(&history, &unpriced(), &asked, now);
        prop_assert_eq!(confirmed.map(|a| a.confirmed_large_change), Ok(expect_held));

        // The boundary: an even price moved by exactly half, both ways.
        let even = half * 2;
        let history = [row(1, 0, 0, micro(even), micro(even))];
        for moved in [even + half, even - half] {
            let asked = request(micro(moved), micro(moved), None);
            prop_assert!(decide(&history, &unpriced(), &asked, now).is_ok());
        }
        for moved in [even + half + 1, even - half - 1] {
            if moved > 0 {
                let asked = request(micro(moved), micro(moved), None);
                prop_assert!(decide(&history, &unpriced(), &asked, now).is_err());
            }
        }
    }

    /// Property 3: the price in force at an instant is the row with the latest
    /// effective time not after it, the last written among equals, and none
    /// when every row is later.
    /// Validates: Requirements 2.7
    #[test]
    fn property_3_the_price_in_force_is_the_latest_effective_row(
        rows in prop::collection::vec((0_i64..20, 0_i64..20), 0..15),
        instant in -2_i64..24,
    ) {
        let rows: Vec<PriceRow> = rows
            .iter()
            .enumerate()
            .map(|(n, (effective, created))| {
                row(n as u128, *effective, *created, Decimal::ONE, Decimal::ONE)
            })
            .collect();
        match in_force(&rows, at(instant)) {
            None => prop_assert!(rows.iter().all(|r| r.effective_at > at(instant))),
            Some(found) => {
                prop_assert!(found.effective_at <= at(instant));
                for other in rows.iter().filter(|r| r.effective_at <= at(instant)) {
                    prop_assert!(other.effective_at <= found.effective_at);
                    if other.effective_at == found.effective_at {
                        prop_assert!(other.created_at <= found.created_at);
                    }
                }
            }
        }
    }

    /// Property 4: whatever is asked, accepted or refused, every row already in
    /// the history is unchanged; an accepted request adds exactly one row and a
    /// refused one adds none; no accepted row has a rate that is not positive
    /// or an effective time before it was written.
    /// Validates: Requirements 2.3, 2.4, 2.5
    #[test]
    fn property_4_the_history_is_append_only(steps in steps()) {
        let mut history: Vec<PriceRow> = Vec::new();
        let mut now = 0_i64;
        for (n, (input, output, cached, offset, confirm, wait)) in steps.into_iter().enumerate() {
            now += wait;
            let mut asked = request(micro(input), micro(output), cached.map(micro));
            asked.effective_at = offset.map(|secs| at(now + secs));
            asked.confirm_large_change = confirm;
            let before = history.clone();
            match append(&history, &asked, at(now), n as u128 + 1) {
                Ok(next) => {
                    prop_assert_eq!(next.len(), before.len() + 1);
                    prop_assert_eq!(&next[..before.len()], &before[..]);
                    let added = &next[before.len()];
                    prop_assert!(added.rates.input > Decimal::ZERO);
                    prop_assert!(added.rates.output > Decimal::ZERO);
                    prop_assert!(added.rates.effective_cached() > Decimal::ZERO);
                    prop_assert!(added.effective_at >= added.created_at);
                    prop_assert!(offset.is_none_or(|secs| secs >= -PAST_GRACE_SECS));
                    history = next;
                }
                Err(Refusal::NotPositive(_)) => {
                    prop_assert!(input <= 0 || output <= 0 || cached.is_some_and(|c| c <= 0));
                    prop_assert_eq!(&history, &before);
                }
                Err(Refusal::InPast { .. }) => {
                    prop_assert!(offset.is_some_and(|secs| secs < -PAST_GRACE_SECS));
                }
                Err(Refusal::NeedsConfirmation { .. }) => prop_assert!(!confirm),
            }
        }
    }
}
