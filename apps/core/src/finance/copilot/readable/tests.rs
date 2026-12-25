use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;
use rust_decimal::Decimal;
use serde_json::{json, Value};
use uuid::Uuid;

use super::*;
use crate::finance::copilot::presets::RULE_CLOSED_PERIOD;
use crate::finance::copilot::reach::registry::all_tools;
use crate::finance::copilot::reach::ToolFacts;
use crate::finance::workflow::types::{ApprovalState, PolicyDecisionRow, PolicyRuleRow};

// ---------------------------------------------------------------------------
// Generators and helpers
// ---------------------------------------------------------------------------

fn money_strategy() -> impl Strategy<Value = Decimal> {
    (0i64..1_000_000_000_000, 0u32..=4).prop_map(|(n, scale)| Decimal::new(n, scale))
}

fn signed_money_strategy() -> impl Strategy<Value = Decimal> {
    (-1_000_000_000_000i64..1_000_000_000_000, 0u32..=4)
        .prop_map(|(n, scale)| Decimal::new(n, scale))
}

fn has_four_digits(s: &str) -> bool {
    s.split_once('.')
        .is_some_and(|(_, frac)| frac.len() == 4 && frac.chars().all(|c| c.is_ascii_digit()))
}

/// One generated balanced journal with the books' facts about its accounts.
#[derive(Debug, Clone)]
struct JournalCase {
    payload: Value,
    facts: JournalFacts,
    /// Debits less credits per account, from the payload.
    net: BTreeMap<String, Decimal>,
    total: Decimal,
}

fn journal_case() -> impl Strategy<Value = JournalCase> {
    (
        1usize..=6,
        prop::collection::vec(
            (
                0usize..6,
                any::<bool>(),
                money_strategy(),
                prop::option::of(0u8..2),
            ),
            1..70,
        ),
        prop::collection::vec(signed_money_strategy(), 6),
        prop::collection::vec(prop::option::of(0u8..2), 6),
        "[ -~]{0,400}",
        prop::option::of("[A-Za-z ]{1,12}"),
    )
        .prop_map(
            |(accounts, raw_lines, balances, roles, description, period)| {
                let number = |i: usize| format!("{}", 1000 + (i % accounts) * 100);
                let mut lines: Vec<(String, Decimal, Decimal, Option<u8>)> = raw_lines
                    .into_iter()
                    .map(|(i, debit, amount, tax)| {
                        if debit {
                            (number(i), amount, Decimal::ZERO, tax)
                        } else {
                            (number(i), Decimal::ZERO, amount, tax)
                        }
                    })
                    .collect();
                let debits: Decimal = lines.iter().map(|l| l.1).sum();
                let credits: Decimal = lines.iter().map(|l| l.2).sum();
                if debits > credits {
                    lines.push((number(0), Decimal::ZERO, debits - credits, None));
                } else if credits > debits {
                    lines.push((number(0), credits - debits, Decimal::ZERO, None));
                }
                let mut net: BTreeMap<String, Decimal> = BTreeMap::new();
                for (n, d, c, _) in &lines {
                    *net.entry(n.clone()).or_insert(Decimal::ZERO) += *d - *c;
                }
                let total: Decimal = lines.iter().map(|l| l.1).sum();
                let payload = json!({
                    "book_id": Uuid::new_v4().to_string(),
                    "accounting_date": "2026-06-15",
                    "description": description,
                    "lines": lines.iter().map(|(n, d, c, tax)| {
                        let mut l = json!({
                            "account_number": n,
                            "debit": d.to_string(),
                            "credit": c.to_string(),
                        });
                        if let Some(t) = tax {
                            l["tax"] = json!({
                                "code": format!("GST{t}"),
                                "rate": "9",
                                "base_amount": "100.0000",
                                "line_seq": 0,
                            });
                        }
                        l
                    }).collect::<Vec<_>>(),
                });
                let mut facts = JournalFacts {
                    period_name: period,
                    accounts: BTreeMap::new(),
                };
                for i in 0..accounts {
                    facts.accounts.insert(
                        number(i),
                        AccountFacts {
                            name: format!("Account {i}"),
                            balance_before: balances[i],
                            tax_role: match roles[i] {
                                Some(0) => Some(TaxRole::TaxPayable),
                                Some(_) => Some(TaxRole::TaxReceivable),
                                None => None,
                            },
                        },
                    );
                }
                JournalCase {
                    payload,
                    facts,
                    net,
                    total,
                }
            },
        )
}

// ---------------------------------------------------------------------------
// Property 2
// ---------------------------------------------------------------------------

// Property 2: journal preview arithmetic. For generated balanced journals,
// opening balances and tax-role mappings, each account's `after` equals
// `before + debit - credit` exactly, total debit equals total credit, exactly
// the accounts mapped to a tax role are flagged, and every amount renders
// through `format_money` with four digits.
// Validates: Requirements 3.3
proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn journal_preview_arithmetic_is_exact(case in journal_case()) {
        let change = journal(&case.payload, "INR", &case.facts).expect("a balanced journal reads");
        let Accounts::Touched { lines, total_debit, total_credit, more } = &change.accounts else {
            return Err(TestCaseError::fail("a journal touches accounts"));
        };
        let line_count = case.payload["lines"].as_array().unwrap().len();
        prop_assert_eq!(total_debit, total_credit);
        prop_assert_eq!(total_debit.as_str(), format_money(&case.total));
        let total = format_money(&case.total);
        prop_assert_eq!(change.amount.as_deref(), Some(total.as_str()));
        prop_assert!(has_four_digits(total_debit));
        // Lines shown are a prefix; the rest is counted in words.
        prop_assert_eq!(more.is_some(), lines.len() < line_count);
        for line in lines {
            prop_assert!(has_four_digits(&line.debit) && has_four_digits(&line.credit));
            let flagged = case.facts.accounts[&line.number].tax_role;
            prop_assert_eq!(line.tax_role, flagged);
        }
        let flagged_in_lines: BTreeSet<&str> = lines
            .iter()
            .filter(|l| l.tax_role.is_some())
            .map(|l| l.number.as_str())
            .collect();
        let mapped_in_lines: BTreeSet<&str> = lines
            .iter()
            .filter(|l| case.facts.accounts[&l.number].tax_role.is_some())
            .map(|l| l.number.as_str())
            .collect();
        prop_assert_eq!(flagged_in_lines, mapped_in_lines);
        let mut balance_changes = 0;
        for c in change.changes.iter().filter(|c| c.field.starts_with("Balance")) {
            balance_changes += 1;
            let number = c.subject.split(' ').next().unwrap();
            let before = case.facts.accounts[number].balance_before;
            let after = before + case.net[number];
            let (before_text, after_text) = (format_money(&before), format_money(&after));
            prop_assert_eq!(c.before.as_deref(), Some(before_text.as_str()));
            prop_assert_eq!(c.after.as_deref(), Some(after_text.as_str()));
            prop_assert!(has_four_digits(c.before.as_deref().unwrap()));
            prop_assert!(has_four_digits(c.after.as_deref().unwrap()));
        }
        prop_assert!(balance_changes > 0 || lines.is_empty());
        prop_assert!(serde_json::to_string(&change).unwrap().len() <= 15 * 1024);
    }
}

#[test]
fn a_long_journal_is_shortened_with_exact_totals_and_fits_the_approval_row() {
    let mut lines = Vec::new();
    for i in 0..200 {
        lines.push(json!({"account_number": format!("{}", 1000 + i), "debit": "1.0000", "credit": "0.0000"}));
    }
    lines.push(json!({"account_number": "4000", "debit": "0.0000", "credit": "200.0000"}));
    let mut facts = JournalFacts::default();
    for i in 0..200 {
        facts.accounts.insert(
            format!("{}", 1000 + i),
            AccountFacts {
                name: "An account with a deliberately long display name".repeat(3),
                balance_before: Decimal::ZERO,
                tax_role: None,
            },
        );
    }
    let payload =
        json!({"accounting_date": "2026-06-15", "description": "x".repeat(2000), "lines": lines});
    let change = journal(&payload, "INR", &facts).unwrap();
    let Accounts::Touched {
        lines,
        total_debit,
        total_credit,
        more,
    } = &change.accounts
    else {
        panic!("touched");
    };
    assert_eq!(total_debit, "200.0000");
    assert_eq!(total_credit, "200.0000");
    assert!(lines.len() <= MAX_JOURNAL_LINES_SHOWN);
    assert_eq!(
        more.as_deref(),
        Some(format!("and {} more lines", 201 - lines.len()).as_str())
    );
    assert!(serde_json::to_string(&change).unwrap().len() <= 15 * 1024);
    // The description is shown whole: what is read is what is stored.
    assert_eq!(change.model_text[0].text, "x".repeat(2000));
}

#[test]
fn an_undated_journal_says_so_and_names_an_account_that_is_not_in_the_chart() {
    let payload = json!({"description": "Advance received", "lines": [
        {"account_number": "1200", "debit": "200000.0000", "credit": "0.0000"},
        {"account_number": "2200", "debit": "0.0000", "credit": "200000.0000"},
    ]});
    let mut facts = JournalFacts::default();
    facts.accounts.insert(
        "1200".into(),
        AccountFacts {
            name: "Bank".into(),
            balance_before: Decimal::ZERO,
            tax_role: None,
        },
    );
    let change = journal(&payload, "INR", &facts).unwrap();
    assert_eq!(
        change.headline,
        "Post a journal of 200000.0000 INR with no date"
    );
    let Accounts::Touched { lines, .. } = &change.accounts else {
        panic!("touched");
    };
    assert_eq!(lines[1].name, "account not in the chart");
    assert!(change
        .changes
        .iter()
        .all(|c| c.subject != "Accounting period"));
}

#[test]
fn model_text_is_quoted_whole_up_to_the_largest_a_tool_accepts() {
    // The memory note's own bound is 4000 characters; the preview shows all of it.
    let note: String = "n".repeat(4000);
    let change = ReadableChange::new(
        "Save a note",
        Accounts::None {
            reason: "none".into(),
        },
        Tax::None {
            reason: "none".into(),
        },
        "undo",
    )
    .with_model_text("Note", &note);
    assert_eq!(change.model_text[0].text, note);
    assert!(!change.model_text[0].text.contains('\u{2026}'));
}

#[test]
fn a_journal_whose_description_cannot_fit_the_approval_row_is_refused_not_shortened() {
    let payload = json!({
        "accounting_date": "2026-06-15",
        "description": "d".repeat(20_000),
        "lines": [
            {"account_number": "1000", "debit": "1.0000", "credit": "0.0000"},
            {"account_number": "4000", "debit": "0.0000", "credit": "1.0000"},
        ]
    });
    let err = journal(&payload, "INR", &JournalFacts::default()).unwrap_err();
    assert!(err.0.contains("too large to review"), "{err}");
}

#[test]
fn a_taxed_journal_reads_its_tax_by_code_and_says_it_cannot_be_undone_in_one_step() {
    let payload = json!({
        "accounting_date": "2026-06-15",
        "description": "sale",
        "lines": [
            {"account_number": "1200", "debit": "118.0000", "credit": "0.0000"},
            {"account_number": "4000", "debit": "0.0000", "credit": "100.0000"},
            {"account_number": "2200", "debit": "0.0000", "credit": "9.0000",
             "tax": {"code": "GST18", "rate": "9", "base_amount": "100.0000", "line_seq": 1}},
            {"account_number": "2210", "debit": "0.0000", "credit": "9.0000",
             "tax": {"code": "GST18", "rate": "9", "base_amount": "100.0000", "line_seq": 1}},
        ]
    });
    let mut facts = JournalFacts::default();
    for (n, role) in [
        ("1200", None),
        ("4000", None),
        ("2200", Some(TaxRole::TaxPayable)),
        ("2210", Some(TaxRole::TaxPayable)),
    ] {
        facts.accounts.insert(
            n.to_string(),
            AccountFacts {
                name: format!("Account {n}"),
                balance_before: Decimal::ZERO,
                tax_role: role,
            },
        );
    }
    let change = journal(&payload, "INR", &facts).unwrap();
    assert_eq!(
        change.tax,
        Tax::Effect {
            net: "100.0000".into(),
            tax: "18.0000".into(),
            total: "118.0000".into(),
            by_code: vec![TaxByCode {
                code: "GST18".into(),
                rate: Some("9".into()),
                tax: "18.0000".into()
            }]
        }
    );
    assert!(change.undo.contains("cannot be undone in one step"));
}

#[test]
fn a_tax_account_without_a_tax_code_is_called_out() {
    let payload = json!({
        "accounting_date": "2026-06-15",
        "lines": [
            {"account_number": "2200", "debit": "5.0000", "credit": "0.0000"},
            {"account_number": "1000", "debit": "0.0000", "credit": "5.0000"},
        ]
    });
    let mut facts = JournalFacts::default();
    facts.accounts.insert(
        "2200".into(),
        AccountFacts {
            name: "GST payable".into(),
            balance_before: Decimal::ZERO,
            tax_role: Some(TaxRole::TaxPayable),
        },
    );
    let change = journal(&payload, "INR", &facts).unwrap();
    let Tax::None { reason } = &change.tax else {
        panic!("no tax effect without a tax code");
    };
    assert!(reason.contains("tax account"), "{reason}");
}

#[test]
fn an_unreadable_journal_is_refused_not_guessed() {
    for bad in [
        json!({"lines": []}),
        json!({"lines": [{"debit": "1"}]}),
        json!({"lines": [{"account_number": "1", "debit": "abc"}]}),
        json!({}),
    ] {
        assert!(
            journal(&bad, "INR", &JournalFacts::default()).is_err(),
            "{bad}"
        );
    }
}

// ---------------------------------------------------------------------------
// Property 1
// ---------------------------------------------------------------------------

/// Every object key in `v`, not descending into `lines` or `model_text`.
fn keys_outside_lines_and_text(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(o) => {
            for (k, child) in o {
                out.insert(k.clone());
                if k != "lines" && k != "model_text" {
                    keys_outside_lines_and_text(child, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|c| keys_outside_lines_and_text(c, out)),
        _ => {}
    }
}

/// Every key the readable change itself defines.
fn schema_keys() -> BTreeSet<&'static str> {
    [
        "version",
        "headline",
        "amount",
        "currency",
        "changes",
        "accounts",
        "tax",
        "lines",
        "model_text",
        "undo",
        "subject",
        "field",
        "before",
        "after",
        "kind",
        "total_debit",
        "total_credit",
        "more",
        "reason",
        "number",
        "name",
        "debit",
        "credit",
        "tax_role",
        "net",
        "total",
        "by_code",
        "code",
        "rate",
        "label",
        "text",
        "description",
        "quantity",
        "unit_price",
        "discount_percent",
        "tax_code",
    ]
    .into_iter()
    .collect()
}

fn raw_keys(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(o) => {
            for (k, child) in o {
                out.insert(k.clone());
                raw_keys(child, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|c| raw_keys(c, out)),
        _ => {}
    }
}

fn uuids_in(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) if Uuid::parse_str(s).is_ok() => out.push(s.clone()),
        Value::Object(o) => o.values().for_each(|c| uuids_in(c, out)),
        Value::Array(a) => a.iter().for_each(|c| uuids_in(c, out)),
        _ => {}
    }
}

fn assert_total(change: &ReadableChange, payload: &Value) -> Result<(), TestCaseError> {
    prop_assert_eq!(change.version, READABLE_VERSION);
    prop_assert!(!change.headline.trim().is_empty());
    prop_assert!(Uuid::parse_str(change.headline.trim()).is_err());
    match &change.accounts {
        Accounts::Touched { lines, .. } => prop_assert!(!lines.is_empty()),
        Accounts::None { reason } => prop_assert!(!reason.trim().is_empty()),
    }
    match &change.tax {
        Tax::Effect { by_code, .. } => prop_assert!(!by_code.is_empty()),
        Tax::None { reason } => prop_assert!(!reason.trim().is_empty()),
    }
    prop_assert!(!change.undo.trim().is_empty());
    for t in &change.model_text {
        prop_assert!(!t.label.trim().is_empty() && !t.text.trim().is_empty());
    }
    let value = change.to_value();
    // The change survives its own wire form.
    prop_assert_eq!(
        &serde_json::from_value::<ReadableChange>(value.clone()).unwrap(),
        change
    );
    // No key of the raw payload appears outside `lines` and `model_text`, and no
    // id the payload carried is shown.
    let mut emitted = BTreeSet::new();
    keys_outside_lines_and_text(&value, &mut emitted);
    let mut raw = BTreeSet::new();
    raw_keys(payload, &mut raw);
    let schema = schema_keys();
    for key in raw.iter().filter(|k| !schema.contains(k.as_str())) {
        prop_assert!(!emitted.contains(key), "raw key {key} leaked into {value}");
    }
    let mut ids = Vec::new();
    uuids_in(payload, &mut ids);
    let text = value.to_string();
    for id in ids {
        prop_assert!(!text.contains(&id), "id {id} leaked into {text}");
    }
    Ok(())
}

fn tool_inputs() -> impl Strategy<Value = (String, String, String, String, Decimal, bool, bool)> {
    (
        "[A-Za-z][A-Za-z ]{0,20}",
        "[ -~]{0,60}",
        "[A-Za-z0-9 ]{1,40}",
        "[ -~]{1,80}",
        money_strategy(),
        any::<bool>(),
        any::<bool>(),
    )
}

// Property 1: readable totality. For every offered reach tool and for the
// journal path, over generated payloads and facts, the readable change has a
// non-empty headline that is not a bare UUID, an `accounts` value that is
// touched lines or an explicit none-reason, a `tax` value that is an effect or an
// explicit none-reason, and an undo sentence; its serialisation contains no key
// of the raw payload outside `lines` and `model_text`.
// Validates: Requirements 3.1, 3.2
proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn readable_change_is_total_for_every_tool_and_the_journal(
        (party, memo, number, reason, amount, taxed, with_lines) in tool_inputs(),
        case in journal_case(),
    ) {
        let party_id = Uuid::new_v4().to_string();
        let open_item = Uuid::new_v4().to_string();
        let money = format_money(&amount);
        for tool in all_tools() {
            let (payload, facts): (Value, ToolFacts) = match tool.name() {
                "ar.draft_invoice" | "ap.draft_bill" => {
                    let mut display = serde_json::Map::new();
                    display.insert("party_name".into(), json!(party));
                    display.insert("net".into(), json!(money));
                    display.insert("tax".into(), json!("0.0000"));
                    display.insert("line_count".into(), json!(1));
                    if taxed {
                        display.insert(
                            "tax_by_code".into(),
                            json!([{"code": "GST18", "rate": "18", "tax": "0.0000"}]),
                        );
                    }
                    let lines = if with_lines {
                        json!([{"description": memo, "quantity": "1", "unit_price": money, "tax_code": "GST18"}])
                    } else {
                        json!([])
                    };
                    (
                        json!({
                            "kind": if tool.name() == "ar.draft_invoice" { "INVOICE" } else { "BILL" },
                            "party_id": party_id,
                            "currency": "INR",
                            "memo": memo,
                            "lines": lines,
                        }),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "ar.dispute_item" => {
                    let mut display = serde_json::Map::new();
                    display.insert("document_number".into(), json!(number));
                    (
                        json!({"open_item_id": open_item, "reason": reason}),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "memory.remember" => (json!({"summary": reason}), ToolFacts::default()),
                "party.create" => (
                    json!({
                        "display_name": party,
                        "party_kind": "ORGANIZATION",
                        "roles": ["CUSTOMER", "VENDOR"],
                        "email": "billing@example.com",
                        "notes": memo,
                    }),
                    ToolFacts::default(),
                ),
                "sales.create_order" => {
                    let mut display = serde_json::Map::new();
                    display.insert("customer_name".into(), json!(party));
                    display.insert("order_total".into(), json!(money));
                    display.insert("line_count".into(), json!(1));
                    display.insert("item_labels".into(), json!({"1": party}));
                    (
                        json!({
                            "party_id": party_id,
                            "order_date": "2026-12-02",
                            "requested_date": "2026-12-09",
                            "order_ref": number,
                            "memo": memo,
                            "lines": [{
                                "description": memo,
                                "quantity": "2",
                                "unit_price": money,
                                "discount_percent": "10",
                                "catalog_item_id": open_item,
                            }],
                        }),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "procurement.create_requisition" | "procurement.create_order" => {
                    let mut display = serde_json::Map::new();
                    display.insert("vendor_name".into(), json!(party));
                    display.insert("line_count".into(), json!(1));
                    (
                        json!({
                            "vendor_id": party_id,
                            "currency": "INR",
                            "needed_by": "2027-01-05",
                            "justification": memo,
                            "lines": [{
                                "description": memo,
                                "quantity": "2",
                                "unit_price": money,
                                "kind": "GOODS",
                            }],
                        }),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "expenses.register_claim" => {
                    let mut display = serde_json::Map::new();
                    display.insert("employee_name".into(), json!(party));
                    display.insert("claim_reference".into(), json!(number));
                    display.insert("total".into(), json!(money));
                    display.insert("line_count".into(), json!(1));
                    (
                        json!({
                            "employee_party_id": party_id,
                            "claim_reference": number,
                            "report_date": "2026-11-28",
                            "currency": "INR",
                            "memo": memo,
                            "lines": [{
                                "description": memo,
                                "expense_date": "2026-11-26",
                                "category": "TRAVEL",
                                "amount": money,
                            }],
                        }),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "payables.register_bill" => {
                    let mut display = serde_json::Map::new();
                    display.insert("vendor_name".into(), json!(party));
                    display.insert("vendor_reference".into(), json!(number));
                    display.insert("draft_ref".into(), json!(number));
                    display.insert("total".into(), json!(money));
                    display.insert("line_count".into(), json!(2));
                    (
                        json!({
                            "header_id": open_item,
                            "vendor_reference": number,
                            "vendor_invoice_date": "2026-11-20",
                        }),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "payables.submit_bill" => {
                    let mut display = serde_json::Map::new();
                    display.insert("vendor_name".into(), json!(party));
                    display.insert("vendor_reference".into(), json!(number));
                    display.insert("status".into(), json!("Received"));
                    (
                        json!({"bill_id": party_id, "accounting_date": "2026-11-30"}),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "expenses.submit_claim" => {
                    let mut display = serde_json::Map::new();
                    display.insert("employee_name".into(), json!(party));
                    display.insert("claim_reference".into(), json!(number));
                    display.insert("line_count".into(), json!(2));
                    display.insert("status".into(), json!("Draft"));
                    (
                        json!({"claim_id": party_id, "accounting_date": "2026-11-30"}),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "ar.record_promise" => {
                    let mut display = serde_json::Map::new();
                    display.insert("document_number".into(), json!(number));
                    display.insert("party_name".into(), json!(party));
                    (
                        json!({"open_item_id": open_item, "promised_date": "2026-12-15", "note": reason}),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "procurement.submit_order" => {
                    let mut display = serde_json::Map::new();
                    display.insert("vendor_name".into(), json!(party));
                    display.insert("po_ref".into(), json!(number));
                    display.insert("created_on".into(), json!("2026-11-20"));
                    display.insert("status".into(), json!("Draft"));
                    display.insert("line_count".into(), json!(1));
                    display.insert("lines".into(), json!([{"description": memo, "quantity": "1", "unit_price": money}]));
                    (
                        json!({"order_id": party_id}),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "procurement.submit_requisition" => {
                    let mut display = serde_json::Map::new();
                    display.insert("vendor_name".into(), json!(party));
                    display.insert("needed_by".into(), json!("2027-01-05"));
                    display.insert("justification".into(), json!(reason));
                    display.insert("created_on".into(), json!("2026-11-21"));
                    display.insert("status".into(), json!("Draft"));
                    display.insert("line_count".into(), json!(1));
                    display.insert("lines".into(), json!([{"description": memo, "quantity": "1", "unit_price": money}]));
                    (
                        json!({"requisition_id": party_id}),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "sales.invoice_order" => {
                    let mut display = serde_json::Map::new();
                    display.insert("customer_name".into(), json!(party));
                    display.insert("order_number".into(), json!(number));
                    display.insert("invoice_total".into(), json!(money));
                    display.insert("line_count".into(), json!(1));
                    display.insert("lines".into(), json!([{"description": memo, "quantity": "1", "unit_price": money, "discount_percent": "0"}]));
                    (
                        json!({"order_id": open_item, "due_date": "2027-01-05", "memo": memo}),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "recon.find_matches" => {
                    let mut display = serde_json::Map::new();
                    display.insert("account".into(), json!(party));
                    display.insert("window".into(), json!(number));
                    (
                        json!({"session_id": open_item}),
                        ToolFacts {
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "close.check_readiness" => {
                    let mut display = serde_json::Map::new();
                    display.insert("period".into(), json!(number));
                    display.insert("checklist".into(), json!(memo));
                    (
                        json!({"run_id": open_item}),
                        ToolFacts {
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "payables.hold_payment" => {
                    let mut display = serde_json::Map::new();
                    display.insert("document_number".into(), json!(number));
                    display.insert("vendor".into(), json!(party));
                    (
                        json!({"open_item_id": open_item, "reason": reason}),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "ar.issue_invoice" | "payables.post_bill" => {
                    let mut display = serde_json::Map::new();
                    display.insert("customer".into(), json!(party));
                    display.insert("vendor".into(), json!(party));
                    display.insert("draft_ref".into(), json!(number));
                    display.insert("vendor_reference".into(), json!(number));
                    display.insert("series".into(), json!("INV"));
                    display.insert("net".into(), json!(money));
                    display.insert("tax".into(), json!("0.0000"));
                    display.insert("line_count".into(), json!(1));
                    if taxed {
                        display.insert(
                            "tax_by_code".into(),
                            json!([{"code": "GST18", "rate": "18", "tax": "0.0000"}]),
                        );
                    }
                    if with_lines {
                        display.insert(
                            "lines".into(),
                            json!([{"description": memo, "quantity": "1", "total": money}]),
                        );
                    }
                    let payload = if tool.name() == "ar.issue_invoice" {
                        json!({"invoice_id": open_item, "issue_date": "2026-12-08"})
                    } else {
                        json!({"bill_id": open_item})
                    };
                    (
                        payload,
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "purchases.record_expense" | "bank.categorize_line" => {
                    let mut display = serde_json::Map::new();
                    display.insert("bank".into(), json!(party));
                    display.insert("money_in".into(), json!(taxed));
                    for prefix in ["bank_ledger", "expense", "category"] {
                        display.insert(format!("{prefix}_number"), json!("5000"));
                        display.insert(format!("{prefix}_name"), json!(party));
                    }
                    let payload = if tool.name() == "purchases.record_expense" {
                        json!({
                            "bank_account_id": party_id, "account_id": open_item,
                            "expense_date": "2026-12-08", "amount": money,
                            "memo": memo, "reference": number,
                        })
                    } else {
                        json!({"bank_line_id": party_id, "account_id": open_item, "memo": memo})
                    };
                    (
                        payload,
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "payments.apply_to_open_items" => {
                    let mut display = serde_json::Map::new();
                    display.insert("receipt".into(), json!(taxed));
                    display.insert("party".into(), json!(party));
                    display.insert(
                        "items".into(),
                        json!([{"number": number, "owed": money, "applying": money, "after": "0.0000"}]),
                    );
                    (
                        json!({
                            "payment_id": party_id, "accounting_date": "2026-12-08",
                            "allocations": [{"open_item_id": open_item, "amount": money}],
                        }),
                        ToolFacts {
                            amount: Some(money.clone()),
                            currency: Some("INR".into()),
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "party.update_details" | "catalog.update_item" => {
                    let mut display = serde_json::Map::new();
                    display.insert("name".into(), json!(party));
                    display.insert("code".into(), json!(number));
                    display.insert(
                        "changes".into(),
                        json!([{"field": "Name", "before": party, "after": number}]),
                    );
                    let payload = if tool.name() == "party.update_details" {
                        json!({"party_id": party_id, "display_name": number})
                    } else {
                        json!({"item_id": party_id, "name": number})
                    };
                    (
                        payload,
                        ToolFacts {
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "items.classify" => {
                    let mut display = serde_json::Map::new();
                    display.insert("name".into(), json!(party));
                    display.insert("sku".into(), json!(number));
                    display.insert("code_after".into(), json!("998314 Design services"));
                    display.insert("tax_today".into(), json!(party));
                    if taxed {
                        display.insert("code_before".into(), json!("9983"));
                        display.insert("category_before".into(), json!("gst-5"));
                    }
                    (
                        json!({
                            "catalog_item_id": party_id, "hsn_sac": "998314",
                            "tax_category": "gst-18", "confidence": "0.8", "rationale": memo,
                        }),
                        ToolFacts {
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "bank.open_account" => {
                    let mut display = serde_json::Map::new();
                    display.insert("ledger_account_number".into(), json!(number));
                    display.insert("ledger_account_name".into(), json!(party));
                    (
                        json!({
                            "display_name": party,
                            "institution": memo,
                            "currency": "INR",
                            "last_four": "4821",
                            "connector": "CSV",
                            "ledger_account_id": party_id,
                        }),
                        ToolFacts {
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                "tax.prepare_return" => {
                    let mut display = serde_json::Map::new();
                    display.insert("form".into(), json!("GSTR3B"));
                    display.insert("period".into(), json!("2026-06"));
                    display.insert("place".into(), json!("Karnataka"));
                    display.insert("latest_version".into(), json!(1));
                    display.insert("documents".into(), json!(12));
                    (
                        json!({
                            "registration_id": party_id,
                            "form": "GSTR3B",
                            "period_start": "2026-06",
                            "period_months": 1,
                            "expected_version": 1,
                            "automation_id": open_item,
                        }),
                        ToolFacts {
                            display,
                            ..ToolFacts::default()
                        },
                    )
                }
                other => panic!("no generator for the reach tool {other}: add one here"),
            };
            assert_total(&tool.readable(&payload, &facts), &payload)?;
            assert_total(&tool.approval_view(&payload, &facts), &payload)?;
        }
        let change = journal(&case.payload, "INR", &case.facts).unwrap();
        assert_total(&change, &case.payload)?;
    }
}

// ---------------------------------------------------------------------------
// Property 3
// ---------------------------------------------------------------------------

fn decision_row(outcome: PolicyEffect, fired: &[(&str, PolicyEffect)]) -> PolicyDecisionRow {
    PolicyDecisionRow {
        decision_id: Uuid::nil(),
        entity_id: Uuid::nil(),
        book_id: None,
        policy_set_id: Some(Uuid::nil()),
        policy_revision: "default@1".into(),
        principal: Value::Null,
        membership_id: None,
        authorization_version: 1,
        scopes: Value::Null,
        capabilities: Value::Null,
        command_type: "journal.post".into(),
        contract_version: 1,
        target: Value::Null,
        payload_digest: String::new(),
        channel: Some("MCP".into()),
        input_hash: String::new(),
        input_facts: Value::Null,
        outcome,
        matched_rules: Value::Array(
            fired
                .iter()
                .map(|(k, e)| json!({"rule_key": k, "effect": e.as_str(), "verdict": "fired"}))
                .collect(),
        ),
        explanation: Value::Null,
        command_id: None,
        created_at: None,
    }
}

fn rule_row(key: &str, name: &str, effect: PolicyEffect, condition: Value) -> PolicyRuleRow {
    PolicyRuleRow {
        rule_id: Uuid::nil(),
        policy_set_id: Uuid::nil(),
        ordinal: 1,
        effect,
        rule_key: key.into(),
        name: name.into(),
        condition,
        approval_spec: None,
        created_at: None,
    }
}

/// The refusing rule exactly as the preset builder writes it.
fn closed_rule() -> PolicyRuleRow {
    PolicyRuleRow {
        ordinal: 1,
        ..rule_row(
            RULE_CLOSED_PERIOD,
            "Refuse writes into a period that is not open",
            PolicyEffect::Deny,
            json!([{"op": "fact_eq", "path": "period_open", "value": false}]),
        )
    }
}

fn routine_rule(raw_cap: &str, currency: &str) -> PolicyRuleRow {
    PolicyRuleRow {
        ordinal: 2,
        ..routine_rule_row(raw_cap, currency)
    }
}

fn routine_rule_row(raw_cap: &str, currency: &str) -> PolicyRuleRow {
    rule_row(
        RULE_ROUTINE_JOURNAL,
        // A stored name that predates canonicalisation: it must never be shown.
        &format!("Post journals up to {raw_cap} {currency} in an open period"),
        PolicyEffect::Allow,
        json!([
            {"op": "command_in", "values": ["journal.post"]},
            {"op": "amount_lte", "currency": currency, "value": raw_cap},
            {"op": "fact_eq", "path": "period_open", "value": true}
        ]),
    )
}

fn effect_strategy() -> impl Strategy<Value = PolicyEffect> {
    prop_oneof![
        Just(PolicyEffect::Allow),
        Just(PolicyEffect::Deny),
        Just(PolicyEffect::RequireApproval),
    ]
}

const OPS: &[&str] = &[
    "payments.release",
    "tax.return.gstr3b.file",
    "tax.return.gst.mark_filed",
    "journal.post",
    "commercial.document.draft",
    "agent.memory.record",
    "receivables.open_item.dispute",
];

// Property 3: rule words. For generated operations, review classes, decisions,
// markers and rule sets, the words are a function of those inputs; a floor
// operation never reads other than its floor sentence unless DENY; a
// review-always tool never reads as a floor sentence; a DENY never reads as
// allowed; an ALLOW without `decider = policy` never reads "Done on its own";
// any cap shown equals `format_money` of the condition value.
// Validates: Requirements 3.4, 2.5
proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn rule_words_follow_their_inputs(
        op in prop::sample::select(OPS),
        always in any::<bool>(),
        outcome in effect_strategy(),
        decider_policy in any::<bool>(),
        floor_marker in any::<bool>(),
        unverifiable in any::<bool>(),
        raw_cap in (1u64..100_000_000, 0usize..5).prop_map(|(n, z)| format!("{n}{}", if z == 0 { String::new() } else { format!(".{}", "0".repeat(z)) })),
        with_routine in any::<bool>(),
        with_closed in any::<bool>(),
        with_custom in any::<bool>(),
        fire_routine in any::<bool>(),
        fire_closed in any::<bool>(),
        fire_custom in any::<bool>(),
    ) {
        let review = if always { Review::Always } else { Review::Policy };
        let mut rules = Vec::new();
        let mut fired: Vec<(&str, PolicyEffect)> = Vec::new();
        if with_closed {
            rules.push(closed_rule());
            if fire_closed { fired.push((RULE_CLOSED_PERIOD, PolicyEffect::Deny)); }
        }
        if with_routine {
            rules.push(routine_rule(&raw_cap, "INR"));
            if fire_routine { fired.push((RULE_ROUTINE_JOURNAL, PolicyEffect::Allow)); }
        }
        if with_custom {
            rules.push(rule_row("custom-review", "Review anything for Acme", PolicyEffect::RequireApproval, json!([])));
            if fire_custom { fired.push(("custom-review", PolicyEffect::RequireApproval)); }
        }
        let decision = decision_row(outcome, &fired);
        let mut spec = json!({"kind": "any_member", "quorum": 1, "sod": "none"});
        if decider_policy { spec["decider"] = json!("policy"); }
        if floor_marker { spec["reason"] = json!("floor_rule"); }
        if unverifiable { spec["reason"] = json!("unverifiable_input"); }

        let words = rule_words(op, review, &decision, &spec, &rules);
        prop_assert_eq!(&words, &rule_words(op, review, &decision, &spec, &rules));
        let sentence = words.sentence();
        prop_assert!(!words.outcome_words.is_empty() && !words.rule_words.is_empty());

        if is_floor_operation(op) && outcome != PolicyEffect::Deny {
            let expect = if op == "payments.release" {
                "Held: releasing a payment always needs a person"
            } else {
                "Held: marking a return filed always needs a person"
            };
            prop_assert_eq!(sentence.as_str(), expect);
        } else if always && outcome != PolicyEffect::Deny {
            prop_assert_eq!(sentence.as_str(), "Held: this kind of change always needs a person");
        }
        if always && !is_floor_operation(op) {
            prop_assert!(!sentence.contains("releasing a payment") && !sentence.contains("marking a return"));
        }
        if outcome == PolicyEffect::Deny {
            prop_assert!(sentence.starts_with("Refused: "), "{sentence}");
            prop_assert!(!sentence.contains("Done on its own") && !sentence.starts_with("Allowed"));
        }
        if outcome == PolicyEffect::Allow && !decider_policy {
            prop_assert!(!sentence.contains("Done on its own"), "{sentence}");
        }
        // A hold that no rule and no marker explains reads by its set: an empty
        // set waits for a person on everything; any other set is "outside the
        // rules that let a change through", never a claim about every action.
        let rule_requires_approval = with_custom && fire_custom;
        if outcome == PolicyEffect::RequireApproval
            && !is_floor_operation(op)
            && !always
            && !unverifiable
            && !rule_requires_approval
        {
            // The set is named by what it is: exactly the Routine preset's two
            // rules read as Routine, any other combination is not a claim
            // about a preset.
            let cap = format_money(&Decimal::from_str_exact(&raw_cap).unwrap());
            if with_routine && with_closed && !with_custom {
                let expected = format!(
                    "Held: outside what Routine on its own does without a person \
                     (it only covers journals up to {cap} INR in an open period)"
                );
                prop_assert_eq!(sentence.as_str(), expected.as_str());
            } else if with_closed || with_custom || with_routine {
                prop_assert_eq!(
                    sentence.as_str(),
                    "Held: outside the rules that let a change through without a person"
                );
            } else {
                prop_assert_eq!(
                    sentence.as_str(),
                    "Held: every action waits for a person (Review everything)"
                );
            }
        }
        if sentence.starts_with("Done on its own") {
            prop_assert!(decider_policy && outcome == PolicyEffect::Allow && !is_floor_operation(op) && !always);
        }
        // Every amount shown has exactly four fractional digits and, for the
        // routine rule, equals the condition value through `format_money`.
        let shown_money: Vec<&str> = sentence
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
            .collect();
        for token in &shown_money {
            prop_assert!(has_four_digits(token), "{token} in {sentence}");
        }
        if sentence.contains("Post journals up to") || sentence.contains("Routine on its own does without") {
            let cap = format_money(&Decimal::from_str_exact(&raw_cap).unwrap());
            prop_assert!(sentence.contains(&format!("{cap} INR")), "{sentence}");
        }
    }
}

#[test]
fn the_documented_sentences_read_as_written() {
    let none: Vec<PolicyRuleRow> = Vec::new();
    let spec = json!({"kind": "any_member", "quorum": 1, "sod": "none"});

    let held = rule_words(
        "journal.post",
        Review::Policy,
        &decision_row(PolicyEffect::RequireApproval, &[]),
        &spec,
        &none,
    );
    assert_eq!(
        held.sentence(),
        "Held: every action waits for a person (Review everything)"
    );

    // The whole Routine preset, as stored: a set is called Routine only when it
    // is exactly what the builder produces.
    let routine = [closed_rule(), routine_rule("5000", "INR")];
    let policy_spec =
        json!({"kind": "any_member", "quorum": 1, "sod": "none", "decider": "policy"});
    let done = rule_words(
        "journal.post",
        Review::Policy,
        &decision_row(
            PolicyEffect::Allow,
            &[(RULE_ROUTINE_JOURNAL, PolicyEffect::Allow)],
        ),
        &policy_spec,
        &routine,
    );
    assert_eq!(
        done.sentence(),
        "Done on its own: Post journals up to 5000.0000 INR in an open period"
    );

    let over_cap = rule_words(
        "journal.post",
        Review::Policy,
        &decision_row(PolicyEffect::RequireApproval, &[]),
        &spec,
        &routine,
    );
    assert!(over_cap
        .sentence()
        .starts_with("Held: outside what Routine on its own"));
    assert!(over_cap.sentence().contains("5000.0000 INR"));

    let closed = [closed_rule()];
    let refused = rule_words(
        "journal.post",
        Review::Policy,
        &decision_row(
            PolicyEffect::Deny,
            &[(RULE_CLOSED_PERIOD, PolicyEffect::Deny)],
        ),
        &spec,
        &closed,
    );
    assert_eq!(
        refused.sentence(),
        "Refused: writes into a period that is not open"
    );

    let by_click = rule_words(
        "journal.post",
        Review::Policy,
        &decision_row(
            PolicyEffect::Allow,
            &[(RULE_ROUTINE_JOURNAL, PolicyEffect::Allow)],
        ),
        &spec,
        &routine,
    );
    assert!(by_click.sentence().starts_with("Allowed: "));
    assert!(by_click.sentence().ends_with("a person approved it"));

    let unverifiable = rule_words(
        "journal.post",
        Review::Policy,
        &decision_row(PolicyEffect::RequireApproval, &[]),
        &json!({"kind": "any_member", "quorum": 1, "reason": "unverifiable_input"}),
        &none,
    );
    assert_eq!(
        unverifiable.sentence(),
        "Held: part of this change could not be checked, so a person decides"
    );
}

// ---------------------------------------------------------------------------
// The approval reads
// ---------------------------------------------------------------------------

fn approval(proposal_ref: Option<&str>, preview: Value, op: &str) -> ApprovalRow {
    ApprovalRow {
        approval_id: Uuid::nil(),
        entity_id: Uuid::nil(),
        book_id: None,
        request_nonce: 1,
        operation: op.into(),
        contract_version: 1,
        bound_digest: String::new(),
        source_kind: None,
        source_id: None,
        source_version: None,
        amount: None,
        currency: None,
        beneficiary_id: None,
        beneficiary_revision: None,
        policy_versions: json!({"policy_decision_id": Uuid::nil().to_string()}),
        approver_spec: json!({"kind": "any_member", "quorum": 1, "sod": "none"}),
        expires_at: None,
        impact_preview: preview,
        requester: Value::Null,
        requester_membership_id: None,
        requester_auth_version: None,
        request_channel: Some("MCP".into()),
        proposal_ref: proposal_ref.map(str::to_string),
        state: ApprovalState::Requested,
        decided_at: None,
        decision_reason: None,
        consumed_command_id: None,
        work_item_id: None,
        evidence_id: None,
        created_at: None,
        updated_at: None,
        row_version: 1,
    }
}

#[test]
fn only_an_ai_approval_carries_readable_and_rule() {
    let decision = decision_row(PolicyEffect::RequireApproval, &[]);
    let preview = json!({"version": 2, "headline": "Post a journal"});
    let human = approval(None, preview.clone(), "journal.post");
    assert_eq!(
        approval_words(&human, Some(&decision), &[]),
        (Value::Null, Value::Null)
    );
    let ai = approval(Some("copilot:abc"), preview.clone(), "journal.post");
    let (readable, rule) = approval_words(&ai, Some(&decision), &[]);
    assert_eq!(readable, preview);
    assert_eq!(
        rule["text"],
        "Held: every action waits for a person (Review everything)"
    );
    // A journal approved before previews existed has none to show.
    let old = approval(Some("copilot:abc"), json!({}), "journal.post");
    assert_eq!(approval_words(&old, Some(&decision), &[]).0, Value::Null);
    // Without its decision the rule is absent, never guessed.
    assert_eq!(approval_words(&ai, None, &[]).1, Value::Null);
}

/// The `copilot:` reference, the decision id and the approver spec are all
/// supplied by whoever requests an approval, so the words are derived only for an
/// approval the server recorded on the copilot channel and a decision that judges
/// the same operation and digest on that channel.
#[test]
fn a_requester_cannot_borrow_a_decision_to_make_its_approval_read_as_ai() {
    let preview = json!({"version": 2, "headline": "Post a journal"});
    let mut decision = decision_row(PolicyEffect::Allow, &[]);
    decision.payload_digest = "d1".into();
    let mut spec_policy = approval(Some("copilot:abc"), preview.clone(), "journal.post");
    spec_policy.bound_digest = "d1".into();
    spec_policy.approver_spec =
        json!({"kind": "any_member", "quorum": 1, "sod": "none", "decider": "policy"});
    let (_, rule) = approval_words(&spec_policy, Some(&decision), &[]);
    assert_eq!(rule["outcome_words"], "Done on its own");

    // A person's request on another channel is not an AI write at all.
    let mut by_a_person = spec_policy.clone();
    by_a_person.request_channel = Some("REST".into());
    assert_eq!(
        approval_words(&by_a_person, Some(&decision), &[]),
        (Value::Null, Value::Null)
    );
    by_a_person.request_channel = None;
    assert!(!is_ai_approval(&by_a_person));

    // A decision for another operation, another digest or another channel does
    // not judge this approval: its rule stays absent, its stored preview stays.
    let mut other_op = decision.clone();
    other_op.command_type = "payments.release".into();
    let mut other_digest = decision.clone();
    other_digest.payload_digest = "d2".into();
    let mut other_channel = decision.clone();
    other_channel.channel = Some("REST".into());
    for stranger in [&other_op, &other_digest, &other_channel] {
        let (readable, rule) = approval_words(&spec_policy, Some(stranger), &[]);
        assert_eq!(readable, preview);
        assert_eq!(rule, Value::Null);
    }
}

#[test]
fn a_held_write_outside_a_custom_sets_allow_rules_does_not_read_as_every_action_waits() {
    let custom = [rule_row(
        "custom-cap",
        "Journals under 100 USD",
        PolicyEffect::Allow,
        json!([]),
    )];
    let spec = json!({"kind": "any_member", "quorum": 1, "sod": "none"});
    let held = rule_words(
        "journal.post",
        Review::Policy,
        &decision_row(PolicyEffect::RequireApproval, &[]),
        &spec,
        &custom,
    );
    assert_eq!(
        held.sentence(),
        "Held: outside the rules that let a change through without a person"
    );
}

#[test]
fn a_review_always_tool_reads_as_such_on_its_approval() {
    let mut decision = decision_row(PolicyEffect::Allow, &[]);
    decision.command_type = "agent.memory.record".into();
    let ai = approval(
        Some("copilot:abc"),
        json!({"headline": "Save a note for Copilot"}),
        "agent.memory.record",
    );
    let (_, rule) = approval_words(&ai, Some(&decision), &[]);
    assert_eq!(
        rule["text"],
        "Held: this kind of change always needs a person"
    );
}

#[test]
fn undo_sentences_come_from_the_declaration() {
    assert_eq!(
        undo_sentence(Undo::Person("discard the draft")),
        "A person can discard the draft."
    );
    assert!(undo_sentence(Undo::CreationOnly).contains("creates something new"));
    assert_eq!(
        undo_sentence(Undo::Manual("This cannot be undone.")),
        "This cannot be undone."
    );
}

/// The rule in words is for people only. Nothing that assembles a model's
/// prompt, context or tool results calls it, so a later edit that wires rule
/// text into the model path fails here before it ships.
#[test]
fn nothing_on_the_model_path_calls_the_rule_words() {
    for (file, source) in [
        (
            "prompt.rs",
            include_str!("../../../copilot/conversations/prompt.rs"),
        ),
        (
            "runner.rs",
            include_str!("../../../copilot/conversations/runner.rs"),
        ),
        (
            "context.rs",
            include_str!("../../../copilot/conversations/context.rs"),
        ),
        (
            "dispatch.rs",
            include_str!("../../../copilot/conversations/dispatch.rs"),
        ),
        (
            "attachments.rs",
            include_str!("../../../copilot/conversations/attachments.rs"),
        ),
        (
            "trigger_context.rs",
            include_str!("../../../copilot/conversations/trigger_context.rs"),
        ),
        (
            "store.rs",
            include_str!("../../../copilot/conversations/store.rs"),
        ),
        (
            "stream.rs",
            include_str!("../../../copilot/conversations/stream.rs"),
        ),
    ] {
        // Only the shipped code is the model path; a file's own test module
        // may build rule text to prove the model never reads it.
        let shipped = source.split("#[cfg(test)]").next().unwrap_or(source);
        for needle in ["rule_words", "approval_words", "RuleWords"] {
            assert!(
                !shipped.contains(needle),
                "{file} reaches the rule words ({needle}); rule text must stay out of the model"
            );
        }
    }
}

/// A rule that only shares a preset rule's key is never worded as that preset
/// rule: the Autonomy screen would otherwise understate what runs on its own.
#[test]
fn a_rule_that_shares_a_preset_key_reads_from_its_own_data() {
    let broad = rule_row(
        RULE_ROUTINE_JOURNAL,
        "Routine journals",
        PolicyEffect::Allow,
        json!([
            {"op": "command_in", "values": ["journal.post", "journal.reverse", "payments.release"]},
            {"op": "amount_lte", "currency": "INR", "value": "5000"}
        ]),
    );
    let sentence = rule_sentence(&broad);
    assert!(
        sentence.starts_with("Done on its own: Routine journals."),
        "{sentence}"
    );
    assert!(
        sentence.contains("the amount is at most 5000.0000 INR"),
        "{sentence}"
    );
    assert!(
        sentence.contains(&lower_first(&operation_words("payments.release"))),
        "{sentence}"
    );
    assert!(!sentence.contains("in an open period"), "{sentence}");

    let allowed_closed = rule_row(
        RULE_CLOSED_PERIOD,
        "Closed periods are fine",
        PolicyEffect::Allow,
        json!([]),
    );
    let sentence = rule_sentence(&allowed_closed);
    assert_eq!(
        sentence,
        "Done on its own: Closed periods are fine. No conditions are stated."
    );

    // The same keys with exactly the preset's rule read as the preset.
    assert_eq!(
        rule_sentence(&closed_rule()),
        "Refused: writes into a period that is not open"
    );
    assert_eq!(
        rule_sentence(&routine_rule("5000", "INR")),
        "Done on its own: Post journals up to 5000.0000 INR in an open period"
    );

    // The activity log's wording follows the same rule.
    let spec = json!({"decider": "policy"});
    let words = rule_words(
        "journal.post",
        Review::Policy,
        &decision_row(
            PolicyEffect::Allow,
            &[(RULE_ROUTINE_JOURNAL, PolicyEffect::Allow)],
        ),
        &spec,
        &[broad],
    );
    assert_eq!(words.sentence(), "Done on its own: Routine journals");
}
