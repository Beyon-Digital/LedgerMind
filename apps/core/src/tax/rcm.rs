//! Reverse charge: whether the recipient, not the supplier, owes the tax on a
//! supply (India: section 9(3) of the CGST Act for notified supplies from any
//! supplier, section 9(4) for notified supplies from unregistered suppliers).
//!
//! The answer is pack data. A pack lists [`RcmRule`]s and [`reverse_charge`]
//! is a pure function of those rules and the facts of one line, so the fact
//! determination hands the resolver is the same on every path and a pack
//! version that lists no rules behaves as it always did.

use serde::{Deserialize, Serialize};

use crate::tax::pack::{is_category_slug, PackError, PARTY_TREATMENTS};

/// The longest rule key: it becomes part of a registry row key.
pub const RULE_KEY_MAX: usize = 64;

/// One notified supply on which the recipient pays the tax.
///
/// Every key a rule names must match for the rule to apply (the keys are
/// ANDed, the values within a key are ORed).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RcmRule {
    /// Lowercase slug identifying the rule within its pack.
    pub key: String,
    /// `OUTPUT` (the workspace is the supplier, the recipient pays) or
    /// `INPUT` (the workspace is the recipient).
    pub direction: String,
    /// Item categories (lowercase slugs) the rule is limited to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_category: Option<Vec<String>>,
    /// Prefixes of the item's SAC code (digits, beginning `99`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sac_prefix: Option<Vec<String>>,
    /// Counterparty treatments the rule is limited to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party_treatment: Option<Vec<String>>,
    /// The notification or section the rule restates.
    pub source_ref: String,
}

/// What is known about one line when the rules are asked.
#[derive(Debug, Clone, Copy, Default)]
pub struct RcmFacts<'a> {
    /// `OUTPUT` or `INPUT`.
    pub direction: Option<&'a str>,
    /// The item's tax category slug, when it has one.
    pub item_category: Option<&'a str>,
    /// The HSN or SAC code on the item. `None` means the item carries no
    /// code, which no `sac_prefix` matches: an item is a notified service only
    /// when its code says so.
    pub sac: Option<&'a str>,
    /// The counterparty's tax treatment, when known.
    pub party_treatment: Option<&'a str>,
}

/// How a rule stands against the known facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// Every key the rule names is known and matches.
    Matches,
    /// No key fails, but a key the rule names is unknown.
    Undecided,
    /// A known fact fails a key.
    Excluded,
}

fn key_standing(list: Option<&Vec<String>>, fact: Option<&str>) -> Standing {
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

impl RcmRule {
    fn standing(&self, facts: &RcmFacts<'_>) -> Standing {
        let direction = match facts.direction {
            None => Standing::Undecided,
            Some(d) if d == self.direction => Standing::Matches,
            Some(_) => Standing::Excluded,
        };
        let sac = match (&self.sac_prefix, facts.sac) {
            (None, _) => Standing::Matches,
            (Some(_), None) => Standing::Excluded,
            (Some(prefixes), Some(code)) => {
                if prefixes.iter().any(|p| code.starts_with(p.as_str())) {
                    Standing::Matches
                } else {
                    Standing::Excluded
                }
            }
        };
        let parts = [
            direction,
            key_standing(self.item_category.as_ref(), facts.item_category),
            sac,
            key_standing(self.party_treatment.as_ref(), facts.party_treatment),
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

/// Whether reverse charge applies to a line.
///
/// * `None` when the pinned pack lists no rules (`rules` is `None`): an older
///   version keeps its behaviour;
/// * `Some(true)` when a rule matches on the known facts;
/// * `Some(false)` when no rule can match given the known facts;
/// * `None` when no rule matches but one could, because a fact it names
///   (the direction, the item category or the party treatment) is unknown.
pub fn reverse_charge(rules: Option<&[RcmRule]>, facts: &RcmFacts<'_>) -> Option<bool> {
    let rules = rules?;
    let mut undecided = false;
    for rule in rules {
        match rule.standing(facts) {
            Standing::Matches => return Some(true),
            Standing::Undecided => undecided = true,
            Standing::Excluded => {}
        }
    }
    if undecided {
        None
    } else {
        Some(false)
    }
}

/// A SAC prefix is two to eight digits and begins with `99` (the services
/// chapter), so it can never match a goods code.
fn is_sac_prefix(s: &str) -> bool {
    (2..=8).contains(&s.len()) && s.starts_with("99") && s.chars().all(|c| c.is_ascii_digit())
}

/// A rule key: lowercase letters, digits and hyphens, beginning with a letter.
pub(crate) fn is_rule_key(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= RULE_KEY_MAX
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && s.chars().next().is_some_and(|c| c.is_ascii_lowercase())
}

/// Structural validation of a pack's reverse-charge rules: unique slug keys,
/// closed vocabularies, SAC prefixes of digits beginning `99`, a source on
/// every rule.
pub fn validate_rules(pack: &str, rules: &[RcmRule]) -> Result<(), PackError> {
    let mut seen = std::collections::HashSet::new();
    for rule in rules {
        let bad = |what: String| PackError(format!("pack {pack}: rcm rule '{}': {what}", rule.key));
        if !is_rule_key(&rule.key) {
            return Err(bad(
                "key must be lowercase letters, digits and hyphens, starting with a letter".into(),
            ));
        }
        if !seen.insert(rule.key.as_str()) {
            return Err(bad("duplicate key".into()));
        }
        if rule.direction != "OUTPUT" && rule.direction != "INPUT" {
            return Err(bad(format!(
                "direction '{}' is not OUTPUT|INPUT",
                rule.direction
            )));
        }
        if let Some(list) = &rule.item_category {
            if list.is_empty() || list.iter().any(|c| !is_category_slug(c)) {
                return Err(bad(
                    "item_category must list lowercase category slugs".into()
                ));
            }
        }
        if let Some(list) = &rule.sac_prefix {
            if list.is_empty() || list.iter().any(|p| !is_sac_prefix(p)) {
                return Err(bad(
                    "sac_prefix must list digit prefixes of two to eight digits beginning 99"
                        .into(),
                ));
            }
        }
        if let Some(list) = &rule.party_treatment {
            if list.is_empty() || list.iter().any(|p| !PARTY_TREATMENTS.contains(&p.as_str())) {
                return Err(bad(format!(
                    "party_treatment must list values of {PARTY_TREATMENTS:?}"
                )));
            }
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

    fn rule(key: &str, f: impl FnOnce(&mut RcmRule)) -> RcmRule {
        let mut r = RcmRule {
            key: key.into(),
            direction: "INPUT".into(),
            item_category: None,
            sac_prefix: None,
            party_treatment: None,
            source_ref: "Notification 13/2017-Central Tax (Rate)".into(),
        };
        f(&mut r);
        r
    }

    fn gta() -> RcmRule {
        rule("gta", |r| {
            r.item_category = Some(vec!["gst-5".into(), "gst-18".into()]);
            r.sac_prefix = Some(vec!["9965".into()]);
        })
    }

    fn facts<'a>(
        direction: Option<&'a str>,
        category: Option<&'a str>,
        sac: Option<&'a str>,
        party: Option<&'a str>,
    ) -> RcmFacts<'a> {
        RcmFacts {
            direction,
            item_category: category,
            sac,
            party_treatment: party,
        }
    }

    #[test]
    fn a_pack_with_no_rules_says_nothing() {
        let f = facts(Some("INPUT"), Some("gst-18"), Some("996511"), None);
        assert_eq!(reverse_charge(None, &f), None);
    }

    #[test]
    fn a_matching_rule_says_true_and_a_pack_with_rules_that_cannot_match_says_false() {
        let rules = [gta()];
        let hit = facts(Some("INPUT"), Some("gst-18"), Some("996511"), None);
        assert_eq!(reverse_charge(Some(&rules), &hit), Some(true));
        // A different service, a different direction, a category the rule
        // does not name: each is known and fails.
        let other_sac = facts(Some("INPUT"), Some("gst-18"), Some("998314"), None);
        let other_direction = facts(Some("OUTPUT"), Some("gst-18"), Some("996511"), None);
        let other_category = facts(Some("INPUT"), Some("gst-40"), Some("996511"), None);
        for f in [other_sac, other_direction, other_category] {
            assert_eq!(reverse_charge(Some(&rules), &f), Some(false), "{f:?}");
        }
        assert_eq!(reverse_charge(Some(&[]), &hit), Some(false));
    }

    #[test]
    fn an_item_with_no_code_is_not_a_notified_service_and_never_makes_the_answer_unknown() {
        let rules = [gta()];
        let uncoded = facts(Some("INPUT"), Some("gst-18"), None, Some("unregistered"));
        assert_eq!(reverse_charge(Some(&rules), &uncoded), Some(false));
    }

    #[test]
    fn an_unknown_category_or_party_treatment_that_a_rule_names_leaves_the_answer_unknown() {
        let by_party = rule("unregistered-notified", |r| {
            r.item_category = Some(vec!["gst-18".into()]);
            r.party_treatment = Some(vec!["unregistered".into()]);
        });
        let rules = [gta(), by_party];
        let no_category = facts(Some("INPUT"), None, Some("996511"), Some("registered"));
        assert_eq!(reverse_charge(Some(&rules), &no_category), None);
        let no_party = facts(Some("INPUT"), Some("gst-18"), Some("998314"), None);
        assert_eq!(reverse_charge(Some(&rules), &no_party), None);
        let unregistered = facts(
            Some("INPUT"),
            Some("gst-18"),
            Some("998314"),
            Some("unregistered"),
        );
        assert_eq!(reverse_charge(Some(&rules), &unregistered), Some(true));
        let registered = facts(
            Some("INPUT"),
            Some("gst-18"),
            Some("998314"),
            Some("registered"),
        );
        assert_eq!(reverse_charge(Some(&rules), &registered), Some(false));
        // A match wins over a rule that could match.
        let matched = facts(Some("INPUT"), Some("gst-18"), Some("996511"), None);
        assert_eq!(reverse_charge(Some(&rules), &matched), Some(true));
    }

    #[test]
    fn validation_refuses_each_malformed_rule() {
        let ok = [gta()];
        validate_rules("p", &ok).unwrap();
        let cases: Vec<(RcmRule, &str)> = vec![
            (rule("Bad_Key", |_| {}), "key must be lowercase"),
            (rule("", |_| {}), "key must be lowercase"),
            (
                rule("x", |r| r.direction = "BOTH".into()),
                "direction 'BOTH'",
            ),
            (
                rule("x", |r| r.item_category = Some(vec![])),
                "item_category",
            ),
            (
                rule("x", |r| r.item_category = Some(vec!["GST 18".into()])),
                "item_category",
            ),
            (
                rule("x", |r| r.sac_prefix = Some(vec!["8703".into()])),
                "sac_prefix",
            ),
            (
                rule("x", |r| {
                    r.sac_prefix = Some(vec!["99".into(), "99a".into()])
                }),
                "sac_prefix",
            ),
            (
                rule("x", |r| r.sac_prefix = Some(vec!["996511234".into()])),
                "sac_prefix",
            ),
            (
                rule("x", |r| r.party_treatment = Some(vec!["friend".into()])),
                "party_treatment",
            ),
            (rule("x", |r| r.source_ref = "  ".into()), "source_ref"),
        ];
        for (bad, why) in cases {
            let err = validate_rules("p", &[bad]).unwrap_err().0;
            assert!(err.contains(why), "{err} should mention {why}");
        }
        let err = validate_rules("p", &[gta(), gta()]).unwrap_err().0;
        assert!(err.contains("duplicate key"), "{err}");
    }

    fn arb_rule() -> impl Strategy<Value = RcmRule> {
        (
            prop::sample::select(vec!["INPUT", "OUTPUT"]),
            prop::option::of(prop::collection::vec(
                prop::sample::select(vec!["gst-5", "gst-18", "gst-40"]),
                1..3,
            )),
            prop::option::of(prop::collection::vec(
                prop::sample::select(vec!["9965", "99821", "997211"]),
                1..3,
            )),
            prop::option::of(prop::collection::vec(
                prop::sample::select(vec!["registered", "unregistered", "composition"]),
                1..3,
            )),
        )
            .prop_map(|(d, c, s, p)| RcmRule {
                key: "r".into(),
                direction: d.into(),
                item_category: c.map(|v| v.into_iter().map(String::from).collect()),
                sac_prefix: s.map(|v| v.into_iter().map(String::from).collect()),
                party_treatment: p.map(|v| v.into_iter().map(String::from).collect()),
                source_ref: "s".into(),
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Learning a fact only decides: whatever the answer was with a fact
        /// unknown, `Some(true)` and `Some(false)` stay the same once it is
        /// known, so only `None` changes.
        #[test]
        fn learning_a_fact_never_reverses_a_known_answer(
            rules in prop::collection::vec(arb_rule(), 0..5),
            direction in prop::option::of(prop::sample::select(vec!["INPUT", "OUTPUT"])),
            category in prop::option::of(prop::sample::select(vec!["gst-5", "gst-18", "gst-40"])),
            sac in prop::option::of(prop::sample::select(vec!["996511", "998211", "997211", "998314", "8703"])),
            party in prop::option::of(prop::sample::select(vec!["registered", "unregistered", "composition"])),
        ) {
            let rules: Vec<RcmRule> = rules
                .into_iter()
                .enumerate()
                .map(|(i, mut r)| { r.key = format!("r{i}"); r })
                .collect();
            let full = facts(direction, category, sac, party);
            let answer = reverse_charge(Some(&rules), &full);
            for less in [
                facts(None, category, sac, party),
                facts(direction, None, sac, party),
                facts(direction, category, sac, None),
            ] {
                let weaker = reverse_charge(Some(&rules), &less);
                if let Some(known) = weaker {
                    prop_assert_eq!(answer, Some(known));
                }
            }
            // Rule order is irrelevant.
            let mut reversed = rules.clone();
            reversed.reverse();
            prop_assert_eq!(answer, reverse_charge(Some(&reversed), &full));
        }
    }
}
