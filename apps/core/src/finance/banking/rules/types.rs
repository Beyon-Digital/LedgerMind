//! What a rule is, and the checks that need no database.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde_json::{json, Value};
use uuid::Uuid;

use super::super::error::BankingError;
use super::matcher::fold;
use crate::finance::commercial::documents::input_credit::check_code;
use crate::finance::quick_entry::PurchaseFacts;
use crate::render::format_money;

/// Most active rules a workspace may hold.
pub const MAX_ACTIVE_RULES: usize = 200;
pub const MAX_NAME: usize = 120;
pub const MAX_TEXT: usize = 255;
pub const MAX_MEMO: usize = 255;
pub const MAX_TAX_CODE: usize = 64;
/// Highest priority number (a rule's place in the order, lowest first).
pub const MAX_PRIORITY: i32 = 1_000_000;

/// Which way the money moved, as a person says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::In => "IN",
            Direction::Out => "OUT",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "IN" => Some(Direction::In),
            "OUT" => Some(Direction::Out),
            _ => None,
        }
    }
}

/// How the rule's text is compared with the line's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextOp {
    Contains,
    Equals,
    StartsWith,
}

impl TextOp {
    pub fn as_str(self) -> &'static str {
        match self {
            TextOp::Contains => "CONTAINS",
            TextOp::Equals => "EQUALS",
            TextOp::StartsWith => "STARTS_WITH",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "CONTAINS" => Some(TextOp::Contains),
            "EQUALS" => Some(TextOp::Equals),
            "STARTS_WITH" => Some(TextOp::StartsWith),
            _ => None,
        }
    }
}

/// What a person fills in: the condition, the outcome and the flag.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleDraft {
    pub name: String,
    pub direction: Direction,
    pub text_op: TextOp,
    pub text_value: String,
    pub amount_min: Option<Decimal>,
    pub amount_max: Option<Decimal>,
    pub bank_account_id: Option<Uuid>,
    /// Nil only in a preview, before an account is chosen.
    pub account_id: Uuid,
    pub tax_code: Option<String>,
    /// What the money buys, as an item or an HSN or SAC code: the bill's line
    /// carries it, so its tax can be claimed. Never a person's own answer on
    /// credit: whoever categorises a line decides that line.
    pub catalog_item_id: Option<Uuid>,
    pub hsn_sac: Option<String>,
    pub party_id: Option<Uuid>,
    pub memo: Option<String>,
    /// `None`: last for a new rule, unchanged for an existing one.
    pub priority: Option<i32>,
    pub auto_apply: bool,
}

fn blank_to_none(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

fn bounded(text: &str, max: usize, reason: &str) -> Result<(), BankingError> {
    if text.chars().count() > max || text.chars().any(char::is_control) {
        return Err(BankingError::forbidden(reason));
    }
    Ok(())
}

impl RuleDraft {
    /// Trim the text and check everything that needs no database.
    pub fn checked(self) -> Result<Self, BankingError> {
        let mut rule = self.checked_condition()?;
        rule.name = rule.name.trim().to_string();
        rule.tax_code = blank_to_none(rule.tax_code);
        rule.memo = blank_to_none(rule.memo);
        if rule.name.is_empty() {
            return Err(BankingError::forbidden("rule_name_required"));
        }
        bounded(&rule.name, MAX_NAME, "rule_name_invalid")?;
        if let Some(memo) = &rule.memo {
            bounded(memo, MAX_MEMO, "rule_memo_invalid")?;
        }
        if let Some(code) = &rule.tax_code {
            bounded(code, MAX_TAX_CODE, "rule_tax_code_invalid")?;
        }
        // The same refusal `banking.line.categorize` makes, at the time a
        // person can still fix it.
        if rule.tax_code.is_some() && rule.party_id.is_none() {
            return Err(BankingError::forbidden(match rule.direction {
                Direction::In => "customer_required_for_tax",
                Direction::Out => "vendor_required_for_tax",
            }));
        }
        rule.hsn_sac = blank_to_none(rule.hsn_sac);
        check_code(rule.catalog_item_id, rule.hsn_sac.as_deref())
            .map_err(BankingError::forbidden)?;
        if rule.states_the_purchase()
            && (rule.direction == Direction::In || !rule.makes_a_document())
        {
            return Err(BankingError::forbidden("purchase_facts_need_a_bill"));
        }
        if rule.auto_apply && rule.makes_a_document() {
            return Err(BankingError::forbidden("auto_apply_needs_a_journal_rule"));
        }
        Ok(rule)
    }

    /// Check only what decides which lines match, which is all a preview needs:
    /// a person sees the lines before they have chosen where to file them.
    pub fn checked_condition(mut self) -> Result<Self, BankingError> {
        self.text_value = self.text_value.trim().to_string();
        if fold(&self.text_value).is_empty() {
            return Err(BankingError::forbidden("rule_text_required"));
        }
        bounded(&self.text_value, MAX_TEXT, "rule_text_invalid")?;
        if [self.amount_min, self.amount_max]
            .iter()
            .flatten()
            .any(|a| *a <= Decimal::ZERO)
        {
            return Err(BankingError::forbidden("rule_amount_not_positive"));
        }
        if let (Some(min), Some(max)) = (self.amount_min, self.amount_max) {
            if min > max {
                return Err(BankingError::forbidden("rule_amount_range_reversed"));
            }
        }
        if self
            .priority
            .is_some_and(|p| !(1..=MAX_PRIORITY).contains(&p))
        {
            return Err(BankingError::forbidden("rule_priority_out_of_range"));
        }
        Ok(self)
    }

    /// `banking.line.categorize` issues a bill or an invoice for this outcome
    /// instead of posting one journal (`quick_entry::post`).
    pub fn makes_a_document(&self) -> bool {
        self.tax_code.is_some() || (self.direction == Direction::Out && self.party_id.is_some())
    }

    fn states_the_purchase(&self) -> bool {
        self.catalog_item_id.is_some() || self.hsn_sac.is_some()
    }

    /// What the entry a line gets says about the purchase.
    pub fn purchase(&self) -> PurchaseFacts {
        PurchaseFacts {
            catalog_item_id: self.catalog_item_id,
            hsn_sac: self.hsn_sac.clone(),
            itc_override: None,
        }
    }

    /// The command payload (what the receipt's digest covers).
    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "name": self.name,
            "direction": self.direction.as_str(),
            "text_op": self.text_op.as_str(),
            "text_value": self.text_value,
            "amount_min": self.amount_min.as_ref().map(format_money),
            "amount_max": self.amount_max.as_ref().map(format_money),
            "bank_account_id": self.bank_account_id.map(|u| u.to_string()),
            "account_id": self.account_id.to_string(),
            "tax_code": self.tax_code,
            "party_id": self.party_id.map(|u| u.to_string()),
            "memo": self.memo,
            "priority": self.priority,
            "auto_apply": self.auto_apply,
        });
        // Only when stated: the digest of any other rule stays what it was.
        if let Some(id) = self.catalog_item_id {
            out["catalog_item_id"] = json!(id.to_string());
        }
        if let Some(code) = &self.hsn_sac {
            out["hsn_sac"] = json!(code);
        }
        out
    }

    /// The draft as a rule, for a preview of something not saved yet. It is
    /// last in the order unless it names a priority.
    pub fn into_unsaved(self) -> RuleRow {
        RuleRow {
            rule_id: Uuid::nil(),
            active: true,
            paused: false,
            priority: self.priority.unwrap_or(i32::MAX),
            created_at: DateTime::<Utc>::MAX_UTC,
            auto_apply_set_by: None,
            row_version: 0,
            draft: self,
        }
    }
}

/// A saved rule (`bank_rules`).
#[derive(Debug, Clone, PartialEq)]
pub struct RuleRow {
    /// Nil for a draft being previewed.
    pub rule_id: Uuid,
    /// Not archived.
    pub active: bool,
    /// Switched off by a person: it keeps its place and matches nothing.
    pub paused: bool,
    pub priority: i32,
    pub created_at: DateTime<Utc>,
    /// Who last saved the rule with auto-apply on, and so whom it posts as; set
    /// exactly while it is on.
    pub auto_apply_set_by: Option<Uuid>,
    pub row_version: i64,
    pub draft: RuleDraft,
}

impl RuleRow {
    pub fn id_text(&self) -> Option<String> {
        (!self.rule_id.is_nil()).then(|| self.rule_id.to_string())
    }

    /// What a line needs to show, and to be categorised by, this rule.
    pub fn suggestion(&self) -> Value {
        json!({
            "rule_id": self.id_text(),
            "name": self.draft.name,
            "row_version": self.row_version,
            "auto_apply": self.draft.auto_apply,
            "account_id": (!self.draft.account_id.is_nil())
                .then(|| self.draft.account_id.to_string()),
            "tax_code": self.draft.tax_code,
            "catalog_item_id": self.draft.catalog_item_id.map(|u| u.to_string()),
            "hsn_sac": self.draft.hsn_sac,
            "party_id": self.draft.party_id.map(|u| u.to_string()),
            "memo": self.draft.memo,
        })
    }
}

#[cfg(test)]
pub(super) fn sample() -> RuleDraft {
    RuleDraft {
        name: "Bank charges".into(),
        direction: Direction::Out,
        text_op: TextOp::Contains,
        text_value: "charges".into(),
        amount_min: None,
        amount_max: None,
        bank_account_id: None,
        account_id: Uuid::from_u128(1),
        tax_code: None,
        catalog_item_id: None,
        hsn_sac: None,
        party_id: None,
        memo: None,
        priority: None,
        auto_apply: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(change: impl FnOnce(&mut RuleDraft)) -> String {
        let mut draft = sample();
        change(&mut draft);
        draft.checked().unwrap_err().reason().to_string()
    }

    #[test]
    fn a_draft_is_trimmed_and_blank_options_are_absent() {
        let mut draft = sample();
        draft.name = "  Bank charges ".into();
        draft.text_value = " charges ".into();
        draft.memo = Some("  ".into());
        draft.tax_code = Some("".into());
        assert_eq!(draft.checked().unwrap(), sample());
    }

    #[test]
    fn what_cannot_be_a_rule_is_refused_by_name() {
        assert_eq!(refused(|d| d.name = " ".into()), "rule_name_required");
        assert_eq!(refused(|d| d.name = "x".repeat(121)), "rule_name_invalid");
        assert_eq!(refused(|d| d.name = "a\nb".into()), "rule_name_invalid");
        assert_eq!(
            refused(|d| d.text_value = "\t ".into()),
            "rule_text_required"
        );
        assert_eq!(
            refused(|d| d.text_value = "x".repeat(256)),
            "rule_text_invalid"
        );
        assert_eq!(
            refused(|d| d.memo = Some("x".repeat(256))),
            "rule_memo_invalid"
        );
        assert_eq!(
            refused(|d| d.amount_min = Some(Decimal::ZERO)),
            "rule_amount_not_positive"
        );
        assert_eq!(
            refused(|d| {
                d.amount_min = Some(Decimal::TWO);
                d.amount_max = Some(Decimal::ONE);
            }),
            "rule_amount_range_reversed"
        );
        assert_eq!(
            refused(|d| d.priority = Some(0)),
            "rule_priority_out_of_range"
        );
        assert_eq!(
            refused(|d| d.tax_code = Some("GST18".into())),
            "vendor_required_for_tax"
        );
        assert_eq!(
            refused(|d| {
                d.direction = Direction::In;
                d.tax_code = Some("GST18".into());
            }),
            "customer_required_for_tax"
        );
    }

    #[test]
    fn what_was_bought_goes_on_a_bill_and_is_an_item_or_a_code() {
        let bill = |d: &mut RuleDraft| {
            d.party_id = Some(Uuid::from_u128(7));
            d.tax_code = Some("GST18".into());
        };
        let mut fine = sample();
        bill(&mut fine);
        fine.hsn_sac = Some(" 998314 ".into());
        let fine = fine.checked().unwrap();
        assert_eq!(fine.purchase().hsn_sac.as_deref(), Some("998314"));
        assert_eq!(fine.purchase().itc_override, None);
        assert_eq!(fine.to_json()["hsn_sac"], "998314");
        assert!(sample().to_json().get("hsn_sac").is_none());
        assert_eq!(
            refused(|d| d.hsn_sac = Some("998314".into())),
            "purchase_facts_need_a_bill"
        );
        assert_eq!(
            refused(|d| {
                bill(d);
                d.direction = Direction::In;
                d.catalog_item_id = Some(Uuid::from_u128(8));
            }),
            "purchase_facts_need_a_bill"
        );
        assert_eq!(
            refused(|d| {
                bill(d);
                d.hsn_sac = Some("998314".into());
                d.catalog_item_id = Some(Uuid::from_u128(8));
            }),
            "item_or_code_not_both"
        );
        assert_eq!(
            refused(|d| {
                bill(d);
                d.hsn_sac = Some("12".into());
            }),
            "invalid_hsn_sac"
        );
    }

    #[test]
    fn auto_apply_is_only_for_rules_that_post_a_journal() {
        let party = Some(Uuid::from_u128(7));
        assert_eq!(
            refused(|d| {
                d.auto_apply = true;
                d.party_id = party;
            }),
            "auto_apply_needs_a_journal_rule"
        );
        assert_eq!(
            refused(|d| {
                d.auto_apply = true;
                d.direction = Direction::In;
                d.party_id = party;
                d.tax_code = Some("GST18".into());
            }),
            "auto_apply_needs_a_journal_rule"
        );
        let mut plain = sample();
        plain.auto_apply = true;
        assert!(plain.clone().checked().is_ok());
        // Money in from a contact, without tax, is one journal.
        plain.direction = Direction::In;
        plain.party_id = party;
        assert!(plain.checked().is_ok());
    }
}
