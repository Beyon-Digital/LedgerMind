//! Does a rule match a line, and which rule wins. Pure: no clock, no database.

use rust_decimal::Decimal;
use serde_json::Value;
use uuid::Uuid;

use super::types::{Direction, RuleRow, TextOp};

/// The facts of a bank line a rule looks at.
#[derive(Debug, Clone, PartialEq)]
pub struct LineFacts {
    pub bank_account_id: Uuid,
    pub direction: Direction,
    pub amount: Decimal,
    /// [`fold`]ed; empty when the line has none.
    description: String,
    payee: String,
}

impl LineFacts {
    pub fn new(
        bank_account_id: Uuid,
        direction: Direction,
        amount: Decimal,
        description: Option<&str>,
        payee: Option<&str>,
    ) -> Self {
        Self {
            bank_account_id,
            direction,
            amount,
            description: fold(description.unwrap_or_default()),
            payee: fold(payee.unwrap_or_default()),
        }
    }

    /// From a row of the review-queue reads (`direction` is `IN` or `OUT`,
    /// `amount` is decimal text). `None` when the row is not such a line.
    pub fn from_item(item: &Value) -> Option<Self> {
        let text = |key: &str| item.get(key).and_then(Value::as_str);
        Some(Self::new(
            Uuid::parse_str(text("bank_account_id")?).ok()?,
            Direction::parse(text("direction")?)?,
            text("amount")?.parse().ok()?,
            text("description"),
            text("payee"),
        ))
    }
}

/// Text as rules compare it: white space runs become one space, and letter
/// case is removed. Upper then lower, so `ß` and `SS` agree, and letter by
/// letter, so a letter folds the same wherever it stands in a word.
pub fn fold(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect()
}

/// An active rule with its text folded once, for testing many lines.
struct Prepared<'a> {
    rule: &'a RuleRow,
    text: String,
}

impl Prepared<'_> {
    fn text_matches(&self, line: &LineFacts) -> bool {
        [&line.description, &line.payee].into_iter().any(|field| {
            !field.is_empty()
                && match self.rule.draft.text_op {
                    TextOp::Contains => field.contains(&self.text),
                    TextOp::Equals => *field == self.text,
                    TextOp::StartsWith => field.starts_with(&self.text),
                }
        })
    }

    fn matches(&self, line: &LineFacts) -> bool {
        let rule = &self.rule.draft;
        rule.direction == line.direction
            && rule
                .bank_account_id
                .is_none_or(|account| account == line.bank_account_id)
            && rule.amount_min.is_none_or(|min| line.amount >= min)
            && rule.amount_max.is_none_or(|max| line.amount <= max)
            && self.text_matches(line)
    }
}

/// A workspace's rules, ready to test lines, in priority order.
pub struct Matcher<'a> {
    rules: Vec<Prepared<'a>>,
}

impl<'a> Matcher<'a> {
    /// Archived rules and rules switched off are left out, whatever the caller
    /// passes.
    pub fn new(rules: impl IntoIterator<Item = &'a RuleRow>) -> Self {
        let mut rules: Vec<Prepared<'a>> = rules
            .into_iter()
            .filter(|rule| rule.active && !rule.paused)
            .map(|rule| Prepared {
                rule,
                text: fold(&rule.draft.text_value),
            })
            .filter(|prepared| !prepared.text.is_empty())
            .collect();
        rules.sort_by_key(|p| (p.rule.priority, p.rule.created_at, p.rule.rule_id));
        Self { rules }
    }

    /// Every rule that matches, the winner first.
    pub fn matching(&self, line: &LineFacts) -> Vec<&'a RuleRow> {
        self.rules
            .iter()
            .filter(|p| p.matches(line))
            .map(|p| p.rule)
            .collect()
    }

    /// The rule that decides this line, if any.
    pub fn winner(&self, line: &LineFacts) -> Option<&'a RuleRow> {
        self.rules.iter().find(|p| p.matches(line)).map(|p| p.rule)
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::{sample, RuleDraft};
    use super::*;

    fn rule(change: impl FnOnce(&mut RuleDraft)) -> RuleRow {
        let mut draft = sample();
        change(&mut draft);
        let mut row = draft.into_unsaved();
        row.rule_id = Uuid::from_u128(1);
        row
    }

    fn line(amount: &str, description: &str, payee: &str) -> LineFacts {
        LineFacts::new(
            Uuid::from_u128(9),
            Direction::Out,
            amount.parse().unwrap(),
            Some(description),
            Some(payee),
        )
    }

    fn wins(rule: &RuleRow, line: &LineFacts) -> bool {
        Matcher::new([rule]).winner(line).is_some()
    }

    #[test]
    fn each_text_condition_looks_at_the_description_and_the_payee() {
        let l = line("10", "Monthly  account CHARGES", "Straße Bank");
        let with = |op: TextOp, text: &str| {
            rule(|d| {
                d.text_op = op;
                d.text_value = text.into();
            })
        };
        assert!(wins(&with(TextOp::Contains, "account charges"), &l));
        assert!(wins(&with(TextOp::Contains, "STRASSE"), &l));
        assert!(wins(&with(TextOp::StartsWith, "monthly account"), &l));
        assert!(!wins(&with(TextOp::StartsWith, "account"), &l));
        assert!(wins(&with(TextOp::Equals, "monthly account charges"), &l));
        assert!(!wins(&with(TextOp::Equals, "monthly account"), &l));
        assert!(!wins(
            &with(TextOp::Contains, "monthly account charges straße"),
            &l
        ));
        // A line with no text matches nothing.
        assert!(!wins(&with(TextOp::Contains, "a"), &line("10", " ", "")));
    }

    #[test]
    fn direction_account_and_amount_all_have_to_hold() {
        let l = line("100.00", "charges", "");
        assert!(wins(&rule(|_| {}), &l));
        assert!(!wins(&rule(|d| d.direction = Direction::In), &l));
        assert!(wins(
            &rule(|d| d.bank_account_id = Some(Uuid::from_u128(9))),
            &l
        ));
        assert!(!wins(
            &rule(|d| d.bank_account_id = Some(Uuid::from_u128(8))),
            &l
        ));
        let amount = |s: &str| Some(s.parse::<Decimal>().unwrap());
        // Bounds are included, and equal bounds mean "exactly".
        for (min, max, expected) in [
            (amount("100"), amount("100.0000"), true),
            (amount("100.0001"), None, false),
            (None, amount("99.9999"), false),
            (amount("50"), None, true),
            (None, amount("100"), true),
        ] {
            let r = rule(|d| {
                d.amount_min = min;
                d.amount_max = max;
            });
            assert_eq!(wins(&r, &l), expected, "{min:?} {max:?}");
        }
    }

    #[test]
    fn a_review_queue_row_is_read_as_a_line() {
        let item = serde_json::json!({
            "bank_account_id": Uuid::from_u128(9).to_string(), "direction": "OUT",
            "amount": "12.5000", "description": "Charges", "payee": null
        });
        assert_eq!(
            LineFacts::from_item(&item),
            Some(line("12.5", "charges", ""))
        );
        assert_eq!(LineFacts::from_item(&serde_json::json!({})), None);
    }
}
