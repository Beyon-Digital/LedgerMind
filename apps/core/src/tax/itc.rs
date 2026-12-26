//! Input-credit eligibility: whether the tax on a purchase may be claimed as
//! credit (India: the blocked credits of section 17(5) of the CGST Act).
//!
//! The rules are pack data. [`evaluate`] is a pure function of those rules
//! and the facts of one line, in the vocabulary of the GST working papers
//! ([`ItcEligibility`]). A fact a rule needs but the line does not have never
//! grants credit: the outcome is `Unreviewed` and the rule is named.

use serde::{Deserialize, Serialize};

use crate::tax::gst::ItcEligibility;
use crate::tax::pack::{is_category_slug, PackError, PARTY_TREATMENTS};
use crate::tax::rcm::is_rule_key;

/// The facts a rule may name. Every key present must match.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ItcWhen {
    /// Item categories (lowercase slugs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_category: Option<Vec<String>>,
    /// Prefixes of the item's HSN or SAC code (digits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hsn_prefix: Option<Vec<String>>,
    /// Counterparty treatments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party_treatment: Option<Vec<String>>,
}

/// One rule that makes input tax ineligible.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ItcRule {
    /// Lowercase slug identifying the rule within its pack.
    pub key: String,
    pub when: ItcWhen,
    /// The outcome when the rule matches: always `INELIGIBLE`.
    pub outcome: String,
    /// Whether the reason is a statutory block (section 17(5)), as opposed to
    /// a condition the person may satisfy.
    pub blocked: bool,
    /// Machine-readable reason, kept on the posted line.
    pub reason_code: String,
    /// The section or notification the rule restates.
    pub source_ref: String,
}

/// What is known about one purchase line when the rules are asked.
#[derive(Debug, Clone, Copy, Default)]
pub struct ItcFacts<'a> {
    pub item_category: Option<&'a str>,
    /// The HSN or SAC code on the item, when it has one.
    pub hsn_sac: Option<&'a str>,
    pub party_treatment: Option<&'a str>,
}

/// What tax becomes when a rule could block it and the line lacks the fact the
/// rule needs. This is the one place that default lives: posting, the tax
/// report, the returns and every preview read the outcome it gives.
/// `Unreviewed` sends the tax to cost until a person says otherwise; `Eligible`
/// would claim it. Either way [`ItcResult::unevaluated`] names the rules.
pub const UNDECIDED: ItcEligibility = ItcEligibility::Unreviewed;

/// The evaluation of one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItcResult {
    pub outcome: ItcEligibility,
    /// A statutory block made the line ineligible.
    pub blocked: bool,
    /// The rule that made the line ineligible.
    pub rule_key: Option<String>,
    /// That rule's reason code.
    pub reason: Option<String>,
    /// Rules that could match but name a fact the line does not have, in key
    /// order. They are why an `Unreviewed` line is unreviewed.
    pub unevaluated: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Matches,
    Undecided,
    Excluded,
}

fn in_list(list: Option<&Vec<String>>, fact: Option<&str>) -> Standing {
    match (list, fact) {
        (None, _) => Standing::Matches,
        (Some(_), None) => Standing::Undecided,
        (Some(list), Some(f)) => {
            if list.iter().any(|v| v == f) {
                Standing::Matches
            } else {
                Standing::Excluded
            }
        }
    }
}

impl ItcRule {
    fn standing(&self, facts: &ItcFacts<'_>) -> Standing {
        let hsn = match (&self.when.hsn_prefix, facts.hsn_sac) {
            (None, _) => Standing::Matches,
            (Some(_), None) => Standing::Undecided,
            (Some(prefixes), Some(code)) => {
                if prefixes.iter().any(|p| code.starts_with(p.as_str())) {
                    Standing::Matches
                } else if prefixes.iter().any(|p| p.starts_with(code)) {
                    // 9963 may or may not be 99633: too short to tell.
                    Standing::Undecided
                } else {
                    Standing::Excluded
                }
            }
        };
        let parts = [
            in_list(self.when.item_category.as_ref(), facts.item_category),
            hsn,
            in_list(self.when.party_treatment.as_ref(), facts.party_treatment),
        ];
        if parts.contains(&Standing::Excluded) {
            Standing::Excluded
        } else if parts.contains(&Standing::Undecided) {
            Standing::Undecided
        } else {
            Standing::Matches
        }
    }
}

/// Evaluate a line against a pack's rules.
///
/// * `Ineligible` when a rule matches on the known facts; a blocking rule
///   is reported in preference to one that is not, then the smallest key;
/// * else [`UNDECIDED`] when a rule could match but names an unknown fact;
/// * else `Eligible`.
///
/// The result does not depend on the order of `rules`.
pub fn evaluate(rules: &[ItcRule], facts: &ItcFacts<'_>) -> ItcResult {
    let mut matched: Option<&ItcRule> = None;
    let mut unevaluated: Vec<String> = Vec::new();
    for rule in rules {
        match rule.standing(facts) {
            Standing::Matches => {
                let better = match matched {
                    None => true,
                    Some(m) => (!rule.blocked, &rule.key) < (!m.blocked, &m.key),
                };
                if better {
                    matched = Some(rule);
                }
            }
            Standing::Undecided => unevaluated.push(rule.key.clone()),
            Standing::Excluded => {}
        }
    }
    unevaluated.sort();
    match matched {
        Some(rule) => ItcResult {
            outcome: ItcEligibility::Ineligible,
            blocked: rule.blocked,
            rule_key: Some(rule.key.clone()),
            reason: Some(rule.reason_code.clone()),
            unevaluated,
        },
        None if !unevaluated.is_empty() => ItcResult {
            outcome: UNDECIDED,
            blocked: false,
            rule_key: None,
            reason: None,
            unevaluated,
        },
        None => ItcResult {
            outcome: ItcEligibility::Eligible,
            blocked: false,
            rule_key: None,
            reason: None,
            unevaluated,
        },
    }
}

/// The stored token for an outcome: `ELIGIBLE`, `INELIGIBLE` or `UNREVIEWED`.
pub fn outcome_token(outcome: ItcEligibility) -> &'static str {
    match outcome {
        ItcEligibility::Eligible => "ELIGIBLE",
        ItcEligibility::Ineligible => "INELIGIBLE",
        ItcEligibility::Unreviewed => "UNREVIEWED",
    }
}

fn is_hsn_prefix(s: &str) -> bool {
    (2..=8).contains(&s.len()) && s.chars().all(|c| c.is_ascii_digit())
}

fn is_reason_code(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Structural validation of a pack's input-credit rules: unique slug keys,
/// closed vocabularies, at least one fact named per rule (a rule that names
/// none would make every purchase ineligible), a reason code and a source.
pub fn validate_rules(pack: &str, rules: &[ItcRule]) -> Result<(), PackError> {
    let mut seen = std::collections::HashSet::new();
    for rule in rules {
        let bad = |what: String| PackError(format!("pack {pack}: itc rule '{}': {what}", rule.key));
        if !is_rule_key(&rule.key) {
            return Err(bad(
                "key must be lowercase letters, digits and hyphens, starting with a letter".into(),
            ));
        }
        if !seen.insert(rule.key.as_str()) {
            return Err(bad("duplicate key".into()));
        }
        if rule.outcome != "INELIGIBLE" {
            return Err(bad(format!("outcome '{}' is not INELIGIBLE", rule.outcome)));
        }
        let w = &rule.when;
        if w.item_category.is_none() && w.hsn_prefix.is_none() && w.party_treatment.is_none() {
            return Err(bad("when must name at least one fact".into()));
        }
        if let Some(list) = &w.item_category {
            if list.is_empty() || list.iter().any(|c| !is_category_slug(c)) {
                return Err(bad(
                    "item_category must list lowercase category slugs".into()
                ));
            }
        }
        if let Some(list) = &w.hsn_prefix {
            if list.is_empty() || list.iter().any(|p| !is_hsn_prefix(p)) {
                return Err(bad(
                    "hsn_prefix must list digit prefixes of two to eight digits".into(),
                ));
            }
        }
        if let Some(list) = &w.party_treatment {
            if list.is_empty() || list.iter().any(|p| !PARTY_TREATMENTS.contains(&p.as_str())) {
                return Err(bad(format!(
                    "party_treatment must list values of {PARTY_TREATMENTS:?}"
                )));
            }
        }
        if !is_reason_code(&rule.reason_code) {
            return Err(bad(
                "reason_code must be lowercase letters, digits and underscores".into(),
            ));
        }
        let source = rule.source_ref.trim();
        if source.is_empty() || source.chars().count() > 256 {
            return Err(bad("source_ref must be 1 to 256 characters".into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn rule(key: &str, blocked: bool, f: impl FnOnce(&mut ItcWhen)) -> ItcRule {
        let mut when = ItcWhen::default();
        f(&mut when);
        ItcRule {
            key: key.into(),
            when,
            outcome: "INELIGIBLE".into(),
            blocked,
            reason_code: format!("{}_blocked", key.replace('-', "_")),
            source_ref: "CGST Act 2017 section 17(5)".into(),
        }
    }

    fn cars() -> ItcRule {
        rule("motor-vehicles", true, |w| {
            w.hsn_prefix = Some(vec!["8703".into(), "8711".into()]);
        })
    }

    fn facts<'a>(c: Option<&'a str>, h: Option<&'a str>, p: Option<&'a str>) -> ItcFacts<'a> {
        ItcFacts {
            item_category: c,
            hsn_sac: h,
            party_treatment: p,
        }
    }

    #[test]
    fn a_matching_rule_makes_the_line_ineligible_with_its_block_and_reason() {
        let rules = [cars()];
        let r = evaluate(&rules, &facts(Some("gst-18"), Some("870323"), None));
        assert_eq!(r.outcome, ItcEligibility::Ineligible);
        assert!(r.blocked);
        assert_eq!(r.rule_key.as_deref(), Some("motor-vehicles"));
        assert_eq!(r.reason.as_deref(), Some("motor_vehicles_blocked"));
        assert!(r.unevaluated.is_empty());
    }

    #[test]
    fn a_line_no_rule_can_match_is_eligible() {
        let rules = [cars()];
        let r = evaluate(&rules, &facts(Some("gst-18"), Some("998314"), None));
        assert_eq!(r.outcome, ItcEligibility::Eligible);
        assert!(!r.blocked && r.rule_key.is_none() && r.unevaluated.is_empty());
        assert_eq!(
            evaluate(&[], &facts(None, None, None)).outcome,
            ItcEligibility::Eligible
        );
    }

    #[test]
    fn a_fact_a_rule_needs_but_the_line_lacks_is_unreviewed_never_eligible() {
        let rules = [
            cars(),
            rule("catering", true, |w| {
                w.hsn_prefix = Some(vec!["99633".into()])
            }),
        ];
        let r = evaluate(&rules, &facts(Some("gst-18"), None, None));
        assert_eq!(r.outcome, ItcEligibility::Unreviewed);
        assert_eq!(r.unevaluated, ["catering", "motor-vehicles"]);
        assert!(!r.blocked && r.rule_key.is_none());
        // A rule naming two facts is undecided while one is unknown and the
        // other matches, and excluded once the known one fails.
        let both = rule("both", true, |w| {
            w.item_category = Some(vec!["gst-18".into()]);
            w.hsn_prefix = Some(vec!["8703".into()]);
        });
        let r = evaluate(
            std::slice::from_ref(&both),
            &facts(Some("gst-18"), None, None),
        );
        assert_eq!(r.outcome, ItcEligibility::Unreviewed);
        let r = evaluate(
            std::slice::from_ref(&both),
            &facts(Some("gst-5"), None, None),
        );
        assert_eq!(r.outcome, ItcEligibility::Eligible);
    }

    #[test]
    fn a_match_beats_a_rule_that_could_match_and_a_blocking_rule_is_reported_first() {
        let soft = rule("a-condition", false, |w| {
            w.hsn_prefix = Some(vec!["8703".into()])
        });
        let hard = rule("z-block", true, |w| {
            w.hsn_prefix = Some(vec!["8703".into()])
        });
        let pending = rule("pending", true, |w| {
            w.item_category = Some(vec!["gst-18".into()])
        });
        let rules = [soft, hard, pending];
        let r = evaluate(&rules, &facts(None, Some("870323"), None));
        assert_eq!(r.outcome, ItcEligibility::Ineligible);
        assert!(r.blocked);
        assert_eq!(r.rule_key.as_deref(), Some("z-block"));
        assert_eq!(r.unevaluated, ["pending"]);
    }

    #[test]
    fn outcome_tokens_are_the_stored_words() {
        assert_eq!(outcome_token(ItcEligibility::Eligible), "ELIGIBLE");
        assert_eq!(outcome_token(ItcEligibility::Ineligible), "INELIGIBLE");
        assert_eq!(outcome_token(ItcEligibility::Unreviewed), "UNREVIEWED");
    }

    #[test]
    fn validation_refuses_each_malformed_rule() {
        validate_rules("p", &[cars()]).unwrap();
        let cases: Vec<(ItcRule, &str)> = vec![
            (
                rule("Bad", true, |w| w.hsn_prefix = Some(vec!["8703".into()])),
                "key must be lowercase",
            ),
            (rule("x", true, |_| {}), "at least one fact"),
            (
                rule("x", true, |w| w.hsn_prefix = Some(vec![])),
                "hsn_prefix",
            ),
            (
                rule("x", true, |w| w.hsn_prefix = Some(vec!["8".into()])),
                "hsn_prefix",
            ),
            (
                rule("x", true, |w| w.hsn_prefix = Some(vec!["87a3".into()])),
                "hsn_prefix",
            ),
            (
                rule("x", true, |w| {
                    w.item_category = Some(vec!["Not A Slug".into()])
                }),
                "item_category",
            ),
            (
                rule("x", true, |w| {
                    w.party_treatment = Some(vec!["friend".into()])
                }),
                "party_treatment",
            ),
            (
                {
                    let mut r = cars();
                    r.outcome = "ELIGIBLE".into();
                    r
                },
                "outcome 'ELIGIBLE'",
            ),
            (
                {
                    let mut r = cars();
                    r.reason_code = "Not Valid".into();
                    r
                },
                "reason_code",
            ),
            (
                {
                    let mut r = cars();
                    r.source_ref = String::new();
                    r
                },
                "source_ref",
            ),
        ];
        for (bad, why) in cases {
            let err = validate_rules("p", &[bad]).unwrap_err().0;
            assert!(err.contains(why), "{err} should mention {why}");
        }
        let err = validate_rules("p", &[cars(), cars()]).unwrap_err().0;
        assert!(err.contains("duplicate key"), "{err}");
    }

    fn arb_rule() -> impl Strategy<Value = ItcRule> {
        (
            prop::option::of(prop::collection::vec(
                prop::sample::select(vec!["gst-5", "gst-18", "gst-40"]),
                1..3,
            )),
            prop::option::of(prop::collection::vec(
                prop::sample::select(vec!["8703", "99633", "9954", "99931"]),
                1..3,
            )),
            prop::option::of(prop::collection::vec(
                prop::sample::select(vec!["registered", "unregistered"]),
                1..3,
            )),
            any::<bool>(),
        )
            .prop_filter("a rule names a fact", |(c, h, p, _)| {
                c.is_some() || h.is_some() || p.is_some()
            })
            .prop_map(|(c, h, p, blocked)| ItcRule {
                key: "r".into(),
                when: ItcWhen {
                    item_category: c.map(|v| v.into_iter().map(String::from).collect()),
                    hsn_prefix: h.map(|v| v.into_iter().map(String::from).collect()),
                    party_treatment: p.map(|v| v.into_iter().map(String::from).collect()),
                },
                outcome: "INELIGIBLE".into(),
                blocked,
                reason_code: "r".into(),
                source_ref: "s".into(),
            })
    }

    #[test]
    fn a_code_too_short_for_a_rule_leaves_it_undecided() {
        let rules = [rule("catering", true, |w| {
            w.hsn_prefix = Some(vec!["99633".into()])
        })];
        let of = |code| evaluate(&rules, &facts(None, Some(code), None));
        assert_eq!(of("9963").outcome, UNDECIDED);
        assert_eq!(of("9963").unevaluated, ["catering"]);
        assert_eq!(of("996331").outcome, ItcEligibility::Ineligible);
        assert_eq!(of("9964").outcome, ItcEligibility::Eligible);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 2 (expense-credit): Short codes decide nothing. A prefix of
        /// a code never gives credit the whole code does not, and never blocks
        /// what the whole code would not.
        /// Validates: Requirements 1.5.
        #[test]
        fn a_shorter_code_never_grants_credit(
            rules in prop::collection::vec(arb_rule(), 0..5),
            hsn in prop::sample::select(
                vec!["87032391", "99633100", "99541100", "99931100", "99831400"]),
            keep in prop::sample::select(vec![4usize, 6]),
        ) {
            let short = evaluate(&rules, &facts(None, Some(&hsn[..keep]), None));
            let whole = evaluate(&rules, &facts(None, Some(hsn), None));
            if short.outcome == ItcEligibility::Eligible {
                prop_assert_eq!(whole.outcome, ItcEligibility::Eligible);
            }
            if short.outcome == ItcEligibility::Ineligible {
                prop_assert_eq!(whole.outcome, ItcEligibility::Ineligible);
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 9: Unknown facts never grant credit. An unknown fact never
        /// grants credit and learning a fact never turns an ineligible line
        /// eligible; the result ignores rule order. What is posted and
        /// reported for each outcome is the database case
        /// `tax_that_is_not_a_credit_becomes_cost`.
        /// Validates: Requirements 5.1, 5.2, 5.3, 5.7.
        #[test]
        fn unknown_facts_never_grant_credit(
            rules in prop::collection::vec(arb_rule(), 0..5),
            category in prop::option::of(prop::sample::select(vec!["gst-5", "gst-18", "gst-40"])),
            hsn in prop::option::of(prop::sample::select(vec!["870323", "996331", "995411", "998314"])),
            party in prop::option::of(prop::sample::select(vec!["registered", "unregistered"])),
        ) {
            let rules: Vec<ItcRule> = rules
                .into_iter()
                .enumerate()
                .map(|(i, mut r)| { r.key = format!("r{i}"); r })
                .collect();
            let full = facts(category, hsn, party);
            let result = evaluate(&rules, &full);
            for less in [
                facts(None, hsn, party),
                facts(category, None, party),
                facts(category, hsn, None),
            ] {
                let weaker = evaluate(&rules, &less);
                // Credit with fewer facts means credit with all of them.
                if weaker.outcome == ItcEligibility::Eligible {
                    prop_assert_eq!(result.outcome, ItcEligibility::Eligible);
                }
                // A refusal stays a refusal when more is learned.
                if weaker.outcome == ItcEligibility::Ineligible {
                    prop_assert_eq!(result.outcome, ItcEligibility::Ineligible);
                }
            }
            let could_match = rules.iter().any(|r| r.standing(&full) != Standing::Excluded);
            prop_assert_eq!(result.outcome == ItcEligibility::Eligible, !could_match);
            let mut reversed = rules.clone();
            reversed.reverse();
            prop_assert_eq!(evaluate(&reversed, &full), result);
        }
    }
}
