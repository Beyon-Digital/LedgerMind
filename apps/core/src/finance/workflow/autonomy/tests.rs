use super::*;

fn request(
    preset: &str,
    cap: Option<&str>,
    currency: Option<&str>,
    rev: Option<i64>,
) -> ApplyPreset {
    ApplyPreset {
        preset: preset.to_string(),
        cap: cap.map(str::to_string),
        currency: currency.map(str::to_string),
        expected_policy_revision: rev,
    }
}

fn refused(r: ApplyPreset) -> String {
    let err = plan(&r).expect_err("refused");
    err.reason().to_string()
}

#[test]
fn a_cap_is_canonicalised_through_format_money() {
    let routine = |cap: &str| {
        plan(&request(
            "routine_on_its_own",
            Some(cap),
            Some("INR"),
            Some(3),
        ))
    };
    for (raw, canonical) in [
        ("5000", "5000.0000"),
        ("5000.5", "5000.5000"),
        (" 0.0001 ", "0.0001"),
        ("12.3400", "12.3400"),
        (
            "999999999999999999999999.9999",
            "999999999999999999999999.9999",
        ),
    ] {
        let (plan, rev) = routine(raw).unwrap_or_else(|e| panic!("{raw}: {e}"));
        assert_eq!(
            plan,
            Plan::Routine {
                cap: canonical.to_string(),
                currency: "INR".to_string()
            }
        );
        assert_eq!(rev, 3);
    }
}

#[test]
fn a_cap_that_is_not_an_exact_positive_amount_with_four_decimals_is_refused() {
    let routine = |cap: &str| {
        refused(request(
            "routine_on_its_own",
            Some(cap),
            Some("INR"),
            Some(1),
        ))
    };
    assert_eq!(routine("0"), "cap_not_positive");
    assert_eq!(routine("-5"), "cap_not_positive");
    assert_eq!(routine("0.0000"), "cap_not_positive");
    assert_eq!(routine("1.23456"), "cap_too_precise");
    assert_eq!(routine("abc"), "cap_invalid");
    assert_eq!(routine(""), "cap_invalid");
    assert_eq!(routine("1e3"), "cap_invalid");
    assert_eq!(routine("1,000"), "cap_invalid");
    assert_eq!(routine("1000000000000000000000000"), "cap_too_large");
}

#[test]
fn the_preset_its_cap_and_its_currency_must_agree() {
    assert_eq!(
        refused(request("routine_on_its_own", None, Some("INR"), Some(1))),
        "cap_required"
    );
    assert_eq!(
        refused(request("routine_on_its_own", Some("5"), None, Some(1))),
        "currency_required"
    );
    for bad in ["inr", "RS", "INRR", "", "I1R"] {
        assert_eq!(
            refused(request("routine_on_its_own", Some("5"), Some(bad), Some(1))),
            "currency_invalid",
            "{bad}"
        );
    }
    assert_eq!(
        refused(request("review_everything", Some("5"), None, Some(1))),
        "preset_takes_no_cap"
    );
    assert_eq!(
        refused(request("review_everything", None, Some("INR"), Some(1))),
        "preset_takes_no_cap"
    );
    for unknown in ["custom", "", "Routine on its own", "routine"] {
        assert_eq!(
            refused(request(unknown, None, None, Some(1))),
            "preset_unknown",
            "{unknown}"
        );
    }
    assert_eq!(
        plan(&request("review_everything", None, None, Some(0)))
            .unwrap()
            .0,
        Plan::ReviewEverything
    );
}

#[test]
fn a_missing_revision_is_a_version_conflict_that_says_so() {
    let err = plan(&request("review_everything", None, None, None)).expect_err("refused");
    assert_eq!(err.code(), "VERSION_CONFLICT");
    assert_eq!(err.reason(), POLICY_REVISION_REQUIRED);
    assert_eq!(stale().code(), "VERSION_CONFLICT");
    assert_eq!(stale().reason(), STALE_POLICY_REVISION);
}

#[test]
fn what_the_ai_can_never_do_is_told_from_the_gates_own_list() {
    let never = never_the_ai();
    assert_eq!(never.len(), EXCLUDED_IN_WORDS.len());
    assert!(never.contains(&"Change these autonomy settings or any other policy".to_string()));
    assert!(never.contains(&"Undo its own work, or mark it as reviewed".to_string()));
}

#[test]
fn what_always_needs_a_person_names_the_floor_and_every_review_always_tool() {
    let always = always_needs_a_person();
    assert_eq!(always[0], "Releasing a payment always needs a person");
    assert_eq!(always[1], "Marking a return filed always needs a person");
    let review_always = all_tools()
        .iter()
        .filter(|t| t.review() == Review::Always)
        .count();
    assert!(review_always >= 1, "memory.remember is review-always");
    assert!(always.len() > 2);
    assert!(always
        .iter()
        .any(|s| s == "Always needs a person: save a note"));
    let distinct: std::collections::BTreeSet<&String> = always.iter().collect();
    assert_eq!(distinct.len(), always.len());
}

#[test]
fn the_summary_says_what_happens_on_its_own() {
    assert_eq!(
        summary(&Preset::ReviewEverything, PolicyEffect::RequireApproval),
        "Nothing is done on its own: every change Copilot proposes waits for a person."
    );
    let routine = summary(
        &Preset::RoutineOnItsOwn {
            cap: "5000.0000".into(),
            currency: "INR".into(),
        },
        PolicyEffect::RequireApproval,
    );
    assert!(routine.starts_with("Journals up to 5000.0000 INR dated in an open period"));
    assert!(routine.contains("not open are refused"));
    assert!(routine.ends_with("Everything else waits for a person."));
    assert_eq!(
        summary(&Preset::Custom, PolicyEffect::Deny),
        "Custom rules apply, listed below. Anything no rule covers is refused."
    );
}
