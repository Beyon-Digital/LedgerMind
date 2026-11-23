//! Autonomy presets (ADR-0011 §3): the two policy sets a workspace owner can
//! choose between, expressed as ordinary policy-set data so no second rules
//! system exists. Activating one is the existing `workflow.policy.upsert_set`
//! command (needs `policy:manage` and a person; an AI-originated call can never
//! reach it, see `act_gate::excluded_reason`).
//!
//! Both are the workspace's `default` set, the one the gate evaluates.

use rust_decimal::Decimal;

use crate::finance::workflow::policy::{rules_digest, DEFAULT_SET_NAME};
use crate::finance::workflow::types::{
    NewPolicyRule, NewPolicySet, PolicyEffect, PolicyRuleRow, PolicySetRow,
};
use crate::render::{format_money, FOUR_PLACES};

/// Rule key that refuses any AI write into a period that is not open.
pub const RULE_CLOSED_PERIOD: &str = "closed-period";
/// Rule key that lets routine, small, in-period writes through on their own.
pub const RULE_ROUTINE_JOURNAL: &str = "routine-journal";

/// Why a preset could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresetError {
    /// The cap is not a positive exact decimal.
    InvalidCap,
    /// The currency is not a three-letter uppercase code.
    InvalidCurrency,
}

impl std::fmt::Display for PresetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PresetError::InvalidCap => write!(f, "the cap must be a positive amount"),
            PresetError::InvalidCurrency => write!(f, "the currency must be a 3-letter code"),
        }
    }
}

impl std::error::Error for PresetError {}

/// "Review everything": every AI write waits for a person. The default for
/// every new workspace; behaves as the product always has, now through the
/// policy engine in every transport.
pub fn review_everything() -> NewPolicySet {
    NewPolicySet {
        name: DEFAULT_SET_NAME.to_string(),
        description: Some(
            "Review everything: every governed action waits for a person's approval.".to_string(),
        ),
        default_effect: PolicyEffect::RequireApproval,
        rules: Vec::new(),
        activate: true,
    }
}

/// "Routine on its own": a journal up to `cap` (in `currency`) dated in an open
/// period is posted without waiting; a write into a period that is not open is
/// refused; everything else, including anything the gate cannot establish a
/// fact for, waits for a person. Payment release and filing stay with a person
/// whatever this says (the gate's floor rules).
pub fn routine_on_its_own(cap: &str, currency: &str) -> Result<NewPolicySet, PresetError> {
    let parsed = Decimal::from_str_exact(cap).map_err(|_| PresetError::InvalidCap)?;
    if parsed <= Decimal::ZERO {
        return Err(PresetError::InvalidCap);
    }
    if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(PresetError::InvalidCurrency);
    }
    Ok(NewPolicySet {
        name: DEFAULT_SET_NAME.to_string(),
        description: Some(format!(
            "Routine on its own: journals up to {cap} {currency} in an open period post without \
             waiting; everything else waits for a person."
        )),
        default_effect: PolicyEffect::RequireApproval,
        rules: vec![
            NewPolicyRule {
                rule_key: RULE_CLOSED_PERIOD.to_string(),
                name: "Refuse writes into a period that is not open".to_string(),
                ordinal: 1,
                effect: PolicyEffect::Deny,
                condition: serde_json::json!([
                    {"op": "fact_eq", "path": "period_open", "value": false}
                ]),
                approval_spec: None,
            },
            NewPolicyRule {
                rule_key: RULE_ROUTINE_JOURNAL.to_string(),
                name: format!("Post journals up to {cap} {currency} in an open period"),
                ordinal: 2,
                effect: PolicyEffect::Allow,
                condition: serde_json::json!([
                    {"op": "command_in", "values": ["journal.post"]},
                    {"op": "amount_lte", "currency": currency, "value": cap},
                    {"op": "fact_eq", "path": "period_open", "value": true}
                ]),
                approval_spec: None,
            },
        ],
        activate: true,
    })
}

/// Which preset a policy set is. A set is a preset only when it is exactly what
/// that preset's builder produces; anything else is [`Preset::Custom`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preset {
    ReviewEverything,
    /// `cap` is the canonical four-decimal amount ([`format_money`]).
    RoutineOnItsOwn {
        cap: String,
        currency: String,
    },
    Custom,
}

impl Preset {
    /// The person-readable name.
    pub fn label(&self) -> &'static str {
        match self {
            Preset::ReviewEverything => "Review everything",
            Preset::RoutineOnItsOwn { .. } => "Routine on its own",
            Preset::Custom => "Custom",
        }
    }

    /// The stable code clients branch on.
    pub fn code(&self) -> &'static str {
        match self {
            Preset::ReviewEverything => "review_everything",
            Preset::RoutineOnItsOwn { .. } => "routine_on_its_own",
            Preset::Custom => "custom",
        }
    }
}

/// A stored rule as the builder's input shape, so both digest the same way.
fn as_new(rule: &PolicyRuleRow) -> NewPolicyRule {
    NewPolicyRule {
        rule_key: rule.rule_key.clone(),
        name: rule.name.clone(),
        ordinal: rule.ordinal,
        effect: rule.effect,
        condition: rule.condition.clone(),
        approval_spec: rule.approval_spec.clone(),
    }
}

/// The digest of stored rules in evaluation order, computed as `upsert_set`
/// computes the one it stores.
fn digest_of(rules: &[PolicyRuleRow]) -> String {
    let mut ordered: Vec<NewPolicyRule> = rules.iter().map(as_new).collect();
    ordered.sort_by(|a, b| (a.ordinal, &a.rule_key).cmp(&(b.ordinal, &b.rule_key)));
    rules_digest(&ordered)
}

/// The cap and currency a routine rule's `amount_lte` condition states, as
/// written (before canonicalising).
fn routine_terms(rules: &[PolicyRuleRow]) -> Option<(String, String)> {
    let rule = rules.iter().find(|r| r.rule_key == RULE_ROUTINE_JOURNAL)?;
    let cond = rule
        .condition
        .as_array()?
        .iter()
        .find(|c| c.get("op").and_then(serde_json::Value::as_str) == Some("amount_lte"))?;
    Some((
        cond.get("value")?.as_str()?.to_string(),
        cond.get("currency")?.as_str()?.to_string(),
    ))
}

/// Judge a set from what decides it: its default effect and its rules. The set
/// is a preset only when the default effect and the digest of its rules equal
/// exactly what the builder produces (for Routine, with the cap and currency
/// read from the set's own routine rule, and a cap that states no more than four
/// decimals, so the canonical cap shown is the cap that applies).
pub fn classify_rules(default_effect: PolicyEffect, rules: &[PolicyRuleRow]) -> Preset {
    let digest = digest_of(rules);
    let review = review_everything();
    if default_effect == review.default_effect && digest == rules_digest(&review.rules) {
        return Preset::ReviewEverything;
    }
    let Some((cap, currency)) = routine_terms(rules) else {
        return Preset::Custom;
    };
    let Ok(amount) = Decimal::from_str_exact(&cap) else {
        return Preset::Custom;
    };
    if amount.round_dp(FOUR_PLACES) != amount {
        return Preset::Custom;
    }
    match routine_on_its_own(&cap, &currency) {
        Ok(built)
            if default_effect == built.default_effect && digest == rules_digest(&built.rules) =>
        {
            Preset::RoutineOnItsOwn {
                cap: format_money(&amount),
                currency,
            }
        }
        _ => Preset::Custom,
    }
}

/// Is this stored rule exactly the rule a preset's builder writes under its key
/// (same effect, condition and approval spec; the name and position are the
/// set's business, and [`classify`] judges the set as a whole)? A rule that only
/// shares a preset rule's key is not, so it must not be worded as one.
pub fn is_preset_rule(rule: &PolicyRuleRow) -> bool {
    let built = match rule.rule_key.as_str() {
        RULE_CLOSED_PERIOD => routine_on_its_own("1", "XXX"),
        RULE_ROUTINE_JOURNAL => {
            let Some((cap, currency)) = routine_terms(std::slice::from_ref(rule)) else {
                return false;
            };
            let Ok(amount) = Decimal::from_str_exact(&cap) else {
                return false;
            };
            if amount.round_dp(FOUR_PLACES) != amount {
                return false;
            }
            routine_on_its_own(&cap, &currency)
        }
        _ => return false,
    };
    built.is_ok_and(|set| {
        set.rules.iter().any(|b| {
            b.rule_key == rule.rule_key
                && b.effect == rule.effect
                && b.condition == rule.condition
                && b.approval_spec == rule.approval_spec
        })
    })
}

/// Judge a stored policy set: [`classify_rules`] over its default effect and
/// rules, and only when the digest the set stored is the digest of those rules,
/// so a set whose recorded digest does not match its rules is Custom.
pub fn classify(set: &PolicySetRow, rules: &[PolicyRuleRow]) -> Preset {
    if set.rules_digest != digest_of(rules) {
        return Preset::Custom;
    }
    classify_rules(set.default_effect, rules)
}

/// A person-readable label for a workspace's active policy set, judged by
/// [`classify`]. Only the label is shown to the model, never a cap amount.
pub fn label_for(set: &PolicySetRow, rules: &[PolicyRuleRow]) -> &'static str {
    classify(set, rules).label()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_everything_has_no_rules_and_requires_approval() {
        let set = review_everything();
        assert_eq!(set.name, DEFAULT_SET_NAME);
        assert_eq!(set.default_effect, PolicyEffect::RequireApproval);
        assert!(set.rules.is_empty());
        assert!(set.activate);
    }

    #[test]
    fn routine_preset_denies_closed_periods_and_caps_the_allow() {
        let set = routine_on_its_own("5000.0000", "INR").unwrap();
        assert_eq!(set.default_effect, PolicyEffect::RequireApproval);
        let deny = &set.rules[0];
        assert_eq!(deny.effect, PolicyEffect::Deny);
        assert_eq!(deny.rule_key, RULE_CLOSED_PERIOD);
        let allow = &set.rules[1];
        assert_eq!(allow.effect, PolicyEffect::Allow);
        let conds = allow.condition.as_array().unwrap();
        assert!(conds.iter().any(|c| c["op"] == "amount_lte"
            && c["value"] == "5000.0000"
            && c["currency"] == "INR"));
        assert!(conds
            .iter()
            .any(|c| c["op"] == "fact_eq" && c["path"] == "period_open" && c["value"] == true));
    }

    #[test]
    fn routine_preset_rejects_bad_caps_and_currencies() {
        for bad in ["0", "-1", "abc", ""] {
            assert_eq!(
                routine_on_its_own(bad, "INR").unwrap_err(),
                PresetError::InvalidCap
            );
        }
        for bad in ["inr", "RS", "INRR", ""] {
            assert_eq!(
                routine_on_its_own("100", bad).unwrap_err(),
                PresetError::InvalidCurrency
            );
        }
    }

    #[test]
    fn only_the_exact_preset_rule_is_a_preset_rule() {
        use serde_json::json;
        let rows = |cap: &str| {
            let set = routine_on_its_own(cap, "INR").unwrap();
            set.rules
                .into_iter()
                .map(|r| PolicyRuleRow {
                    rule_id: uuid::Uuid::nil(),
                    policy_set_id: uuid::Uuid::nil(),
                    ordinal: r.ordinal,
                    effect: r.effect,
                    rule_key: r.rule_key,
                    name: r.name,
                    condition: r.condition,
                    approval_spec: r.approval_spec,
                    created_at: None,
                })
                .collect::<Vec<_>>()
        };
        for rule in rows("5000.0000") {
            assert!(is_preset_rule(&rule), "{rule:?}");
        }
        let mut broader = rows("5000.0000")[1].clone();
        broader.condition = json!([
            {"op": "command_in", "values": ["journal.post", "payments.release"]},
            {"op": "amount_lte", "currency": "INR", "value": "5000.0000"},
            {"op": "fact_eq", "path": "period_open", "value": true}
        ]);
        assert!(!is_preset_rule(&broader));
        let mut no_period = rows("5000.0000")[1].clone();
        no_period.condition = json!([
            {"op": "command_in", "values": ["journal.post"]},
            {"op": "amount_lte", "currency": "INR", "value": "5000.0000"}
        ]);
        assert!(!is_preset_rule(&no_period));
        let mut allowed = rows("5000.0000")[0].clone();
        allowed.effect = PolicyEffect::Allow;
        assert!(!is_preset_rule(&allowed));
        let mut precise = rows("5000.0000")[1].clone();
        precise.condition = json!([
            {"op": "command_in", "values": ["journal.post"]},
            {"op": "amount_lte", "currency": "INR", "value": "5000.00001"},
            {"op": "fact_eq", "path": "period_open", "value": true}
        ]);
        assert!(!is_preset_rule(&precise));
        let mut other = rows("5000.0000")[1].clone();
        other.rule_key = "something-else".into();
        assert!(!is_preset_rule(&other));
    }

    // ---- Property 21 ------------------------------------------------------

    use crate::finance::workflow::types::PolicySetStatus;
    use proptest::prelude::*;

    /// A set as the database would hold it: the builder's output, with the digest
    /// `upsert_set` would store.
    fn stored(set: &NewPolicySet) -> (PolicySetRow, Vec<PolicyRuleRow>) {
        let row = PolicySetRow {
            policy_set_id: uuid::Uuid::nil(),
            entity_id: uuid::Uuid::nil(),
            name: set.name.clone(),
            revision: 1,
            status: PolicySetStatus::Active,
            description: set.description.clone(),
            default_effect: set.default_effect,
            rules_digest: rules_digest(&set.rules),
            created_by: serde_json::Value::Null,
            created_at: None,
            row_version: 1,
        };
        let rules = set
            .rules
            .iter()
            .map(|r| PolicyRuleRow {
                rule_id: uuid::Uuid::nil(),
                policy_set_id: uuid::Uuid::nil(),
                ordinal: r.ordinal,
                effect: r.effect,
                rule_key: r.rule_key.clone(),
                name: r.name.clone(),
                condition: r.condition.clone(),
                approval_spec: r.approval_spec.clone(),
                created_at: None,
            })
            .collect();
        (row, rules)
    }

    /// The same set after a person has written it by hand through `upsert_set`:
    /// its own digest, over whatever rules it now has.
    fn restore(
        mut set: NewPolicySet,
        edit: impl FnOnce(&mut NewPolicySet),
    ) -> (PolicySetRow, Vec<PolicyRuleRow>) {
        edit(&mut set);
        stored(&set)
    }

    // Property 21: preset classification. For generated caps and currencies,
    // `classify(routine_on_its_own(cap, cur))` is Routine on its own with the
    // canonical cap and the currency, and `classify(review_everything())` is
    // Review everything; for generated custom sets that reuse the routine key with
    // a different condition, add a rule, change the default effect, change an
    // ordinal, drop the refusing rule, store a digest that is not their rules', or
    // state a cap with more than four decimals, `classify` is Custom; and
    // `label_for` agrees with `classify`.
    // Validates: Requirements 5.1, 5.5
    proptest! {
        #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn classification_is_exactly_what_the_builders_produce(
            units in 1u64..1_000_000_000_000,
            decimals in 0u32..=4,
            currency in "[A-Z]{3}",
            variant in 0usize..12,
            effect in prop_oneof![Just(PolicyEffect::Allow), Just(PolicyEffect::Deny)],
            ordinal in 3i32..40,
            other_value in "[0-9]{1,6}",
        ) {
            let cap_decimal = Decimal::new(units as i64, decimals);
            let cap = cap_decimal.to_string();
            let canonical = format_money(&cap_decimal);
            let routine = routine_on_its_own(&cap, &currency).unwrap();

            let (set, rules) = stored(&routine);
            prop_assert_eq!(
                classify(&set, &rules),
                Preset::RoutineOnItsOwn { cap: canonical.clone(), currency: currency.clone() }
            );
            prop_assert_eq!(label_for(&set, &rules), "Routine on its own");
            let (set, rules) = stored(&review_everything());
            prop_assert_eq!(classify(&set, &rules), Preset::ReviewEverything);
            prop_assert_eq!(label_for(&set, &rules), "Review everything");

            let (set, rules) = match variant {
                // The routine key with a condition the builder does not write.
                0 => restore(routine.clone(), |s| {
                    s.rules[1].condition = serde_json::json!([
                        {"op": "command_in", "values": ["journal.post"]},
                        {"op": "amount_lte", "currency": currency, "value": cap}
                    ]);
                }),
                1 => restore(routine.clone(), |s| {
                    s.rules[1].condition = serde_json::json!([
                        {"op": "command_in", "values": ["journal.post", "journal.reverse"]},
                        {"op": "amount_lte", "currency": currency, "value": cap},
                        {"op": "fact_eq", "path": "period_open", "value": true}
                    ]);
                }),
                2 => restore(routine.clone(), |s| {
                    s.rules[1].condition = serde_json::json!([
                        {"op": "command_in", "values": ["journal.post"]},
                        {"op": "amount_lte", "currency": currency, "value": cap},
                        {"op": "fact_eq", "path": "period_open", "value": false}
                    ]);
                }),
                // An extra rule.
                3 => restore(routine.clone(), |s| s.rules.push(NewPolicyRule {
                    rule_key: "extra".into(),
                    name: "Extra".into(),
                    ordinal,
                    effect,
                    condition: serde_json::json!([]),
                    approval_spec: None,
                })),
                // A different default effect.
                4 => restore(routine.clone(), |s| s.default_effect = effect),
                // A different ordinal.
                5 => restore(routine.clone(), |s| s.rules[1].ordinal = ordinal),
                // No refusing rule.
                6 => restore(routine.clone(), |s| { s.rules.remove(0); }),
                // A different effect on the routine rule.
                7 => restore(routine.clone(), |s| s.rules[1].effect = PolicyEffect::RequireApproval),
                // A digest that is not the digest of the rules it holds.
                8 => {
                    let (mut set, rules) = stored(&routine);
                    set.rules_digest = rules_digest(&[NewPolicyRule {
                        rule_key: "other".into(),
                        name: other_value.clone(),
                        ordinal: 1,
                        effect,
                        condition: serde_json::json!([]),
                        approval_spec: None,
                    }]);
                    (set, rules)
                }
                // A cap that states more than four decimals.
                9 => stored(&routine_on_its_own(&format!("{units}.00001"), &currency).unwrap()),
                // An empty set with another default effect.
                10 => restore(review_everything(), |s| s.default_effect = effect),
                // An empty set whose stored digest is not the empty digest.
                _ => {
                    let (mut set, rules) = stored(&review_everything());
                    set.rules_digest = rules_digest(&routine.rules);
                    (set, rules)
                }
            };
            prop_assert_eq!(classify(&set, &rules), Preset::Custom, "variant {}", variant);
            prop_assert_eq!(label_for(&set, &rules), "Custom");
            prop_assert_eq!(
                classify_rules(set.default_effect, &rules) == Preset::Custom,
                !matches!(variant, 8 | 11),
                "classify_rules judges rules alone, so only a wrong stored digest differs"
            );
        }
    }

    #[test]
    fn a_routine_cap_written_without_trailing_zeros_is_the_same_preset_with_its_canonical_cap() {
        let (set, rules) = stored(&routine_on_its_own("5000", "INR").unwrap());
        assert_eq!(
            classify(&set, &rules),
            Preset::RoutineOnItsOwn {
                cap: "5000.0000".into(),
                currency: "INR".into()
            }
        );
        assert_eq!(Preset::Custom.code(), "custom");
        assert_eq!(Preset::ReviewEverything.code(), "review_everything");
    }

    #[test]
    fn rules_are_judged_in_evaluation_order_whatever_order_they_arrive_in() {
        let (set, mut rules) = stored(&routine_on_its_own("100", "INR").unwrap());
        rules.reverse();
        assert!(matches!(
            classify(&set, &rules),
            Preset::RoutineOnItsOwn { .. }
        ));
    }
}
