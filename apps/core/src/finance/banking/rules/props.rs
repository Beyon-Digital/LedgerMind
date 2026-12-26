//! Properties 1 and 2 of `.kiro/specs/bank-rules/design.md`: what matching
//! means, and which rule wins. (3 to 6 need a database:
//! `tests/bank_rules_db.rs`.)

use chrono::{DateTime, Utc};
use proptest::prelude::*;
use rust_decimal::Decimal;
use uuid::Uuid;

use super::matcher::{LineFacts, Matcher};
use super::types::{sample, Direction, RuleRow, TextOp};

fn config() -> ProptestConfig {
    ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn words(max: usize) -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec(
        prop::sample::select(vec!["rent", "fee", "café", "straße", "a", "b2", "ün"])
            .prop_map(str::to_string),
        1..max,
    )
}

fn direction() -> impl Strategy<Value = Direction> {
    prop_oneof![Just(Direction::In), Just(Direction::Out)]
}

prop_compose! {
    /// Few values per field, so rules often match and often tie.
    fn rule()(
        id in 1u128..1_000_000,
        active in prop::bool::weighted(0.8),
        paused in prop::bool::weighted(0.2),
        priority in 1i32..4,
        created in 0i64..3,
        direction in direction(),
        text_op in prop_oneof![
            Just(TextOp::Contains), Just(TextOp::Equals), Just(TextOp::StartsWith)
        ],
        text in words(3),
        min in prop::option::of(1i64..400),
        width in prop::option::of(0i64..400),
        account in prop::option::of(1u128..3),
    ) -> RuleRow {
        let mut draft = sample();
        draft.direction = direction;
        draft.text_op = text_op;
        draft.text_value = text.join(" ");
        draft.amount_min = min.map(|c| Decimal::new(c, 2));
        draft.amount_max = width.map(|w| Decimal::new(min.unwrap_or(1) + w, 2));
        draft.bank_account_id = account.map(Uuid::from_u128);
        RuleRow {
            rule_id: Uuid::from_u128(id),
            active,
            paused,
            priority,
            created_at: DateTime::<Utc>::from_timestamp(created, 0).unwrap(),
            auto_apply_set_by: None,
            row_version: 1,
            draft,
        }
    }
}

type RawLine = (u128, Direction, i64, Vec<String>, Vec<String>);

fn raw_line() -> impl Strategy<Value = RawLine> {
    (1u128..3, direction(), 1i64..800, words(5), words(3))
}

fn facts(line: &RawLine, description: &str, payee: &str) -> LineFacts {
    LineFacts::new(
        Uuid::from_u128(line.0),
        line.1,
        Decimal::new(line.2, 2),
        Some(description),
        Some(payee),
    )
}

/// The same words with other spacing and other letter case.
fn restyle(words: &[String], upper: bool, gap: &str) -> String {
    let text = words.join(gap);
    let text = if upper { text.to_uppercase() } else { text };
    format!("{gap}{text}{gap}")
}

/// A second, naive reading of requirement 2.2, over whole words that never
/// contain spaces, to check the matcher against.
fn should_match(rule: &RuleRow, line: &RawLine) -> bool {
    let amount = Decimal::new(line.2, 2);
    let wanted = &rule.draft.text_value;
    let text = [line.3.join(" "), line.4.join(" ")]
        .iter()
        .any(|field| match rule.draft.text_op {
            TextOp::Contains => field.matches(wanted.as_str()).count() > 0,
            TextOp::Equals => field == wanted,
            TextOp::StartsWith => field.strip_prefix(wanted.as_str()).is_some(),
        });
    text && rule.draft.direction == line.1
        && rule
            .draft
            .bank_account_id
            .unwrap_or(Uuid::from_u128(line.0))
            == Uuid::from_u128(line.0)
        && rule.draft.amount_min.unwrap_or(amount) <= amount
        && amount <= rule.draft.amount_max.unwrap_or(amount)
}

proptest! {
    #![proptest_config(config())]

    /// Property 1: matching follows the stated conditions exactly, and letter
    /// case and white space, in the rule or in the line, never change it.
    ///
    /// Validates: Requirements 2.1, 2.2, 2.5
    #[test]
    fn property_1_matching_ignores_case_and_spacing(
        rule in rule(),
        line in raw_line(),
        upper_rule in any::<bool>(),
        upper_line in any::<bool>(),
        gap in prop::sample::select(vec![" ", "   ", "\t", " \n "]),
    ) {
        let mut rule = rule;
        rule.active = true;
        rule.paused = false;
        let expected = should_match(&rule, &line);
        let plain = facts(&line, &line.3.join(" "), &line.4.join(" "));
        prop_assert_eq!(Matcher::new([&rule]).winner(&plain).is_some(), expected);

        let styled_line = facts(
            &line,
            &restyle(&line.3, upper_line, gap),
            &restyle(&line.4, !upper_line, gap),
        );
        let mut styled_rule = rule.clone();
        let wanted: Vec<String> =
            rule.draft.text_value.split(' ').map(str::to_string).collect();
        styled_rule.draft.text_value = restyle(&wanted, upper_rule, gap);
        prop_assert_eq!(Matcher::new([&styled_rule]).winner(&styled_line).is_some(), expected);
    }

    /// Property 2: the winner is the matching active rule that is least by
    /// (priority, created, id), whatever order the rules arrive in; an archived
    /// rule, or one switched off, never matches; a line no rule matches has no
    /// winner.
    ///
    /// Validates: Requirements 2.3, 2.4, 3.6
    #[test]
    fn property_2_the_first_matching_rule_wins(
        rules in prop::collection::vec(rule(), 0..12),
        line in raw_line(),
        seed in any::<prop::sample::Index>(),
    ) {
        let line_facts = facts(&line, &line.3.join(" "), &line.4.join(" "));
        let order = |r: &RuleRow| (r.priority, r.created_at, r.rule_id);
        let expected = rules
            .iter()
            .filter(|r| r.active && !r.paused && should_match(r, &line))
            .map(order)
            .min();
        let mut shuffled: Vec<&RuleRow> = rules.iter().collect();
        if !shuffled.is_empty() {
            let at = seed.index(shuffled.len());
            shuffled.rotate_left(at);
        }
        let matcher = Matcher::new(shuffled);
        prop_assert_eq!(matcher.winner(&line_facts).map(order), expected);
        let matching = matcher.matching(&line_facts);
        prop_assert_eq!(matching.first().map(|r| order(r)), expected);
        prop_assert!(matching.iter().all(|r| r.active && !r.paused));
        prop_assert!(matching.windows(2).all(|w| order(w[0]) <= order(w[1])));
    }
}
