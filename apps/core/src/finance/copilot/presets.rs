//! Autonomy presets (ADR-0011 §3): the two policy sets a workspace owner can
//! choose between, expressed as ordinary policy-set data so no second rules
//! system exists. Activating one is the existing `workflow.policy.upsert_set`
//! command (needs `policy:manage` and a person; an AI-originated call can never
//! reach it, see `act_gate::excluded_reason`).
//!
//! Both are the workspace's `default` set, the one the gate evaluates.

use rust_decimal::Decimal;

use crate::finance::workflow::policy::DEFAULT_SET_NAME;
use crate::finance::workflow::types::{NewPolicyRule, NewPolicySet, PolicyEffect};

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

/// A person-readable label for a workspace's active policy set: which preset
/// it is, judged from its shape. Only the label is shown to the model, never a
/// cap amount.
pub fn label_for(
    set: &crate::finance::workflow::types::PolicySetRow,
    rule_keys: &[String],
) -> &'static str {
    label_for_keys(set.default_effect, rule_keys)
}

/// [`label_for`] from the parts that decide it: the set's default effect and
/// its rule keys.
pub fn label_for_keys(default_effect: PolicyEffect, rule_keys: &[String]) -> &'static str {
    if rule_keys.iter().any(|k| k == RULE_ROUTINE_JOURNAL) {
        "Routine on its own"
    } else if rule_keys.is_empty() && default_effect == PolicyEffect::RequireApproval {
        "Review everything"
    } else {
        "Custom"
    }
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
}
