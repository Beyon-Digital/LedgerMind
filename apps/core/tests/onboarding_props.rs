//! Property tests for client onboarding (spec
//! `.kiro/specs/suite-payments-onboarding-workbench/`, stream 5) that need no
//! database: the starter charts, the chart planner, the CSV reader, the
//! opening-balance planner and the setup checklist are all pure functions.
//!
//! ```text
//! CARGO_INCREMENTAL=0 cargo test --test onboarding_props
//! ```
//!
//! The properties that need real books are in `onboarding_db.rs`.

use std::collections::{BTreeMap, BTreeSet};

use core_lib::accounting::charts;
use core_lib::accounting::AccountType;
use core_lib::finance::accounts::chart_plan::{
    self, after, Action, ChartRow, ExistingAccount, Policy,
};
use core_lib::finance::accounts::import::parse_csv;
use core_lib::finance::setup::checklist::{self, Facts, State};
use core_lib::finance::setup::opening::{
    self, BalanceLine, Books, ChartAccount, OpenItem, OpeningInput,
};
use core_lib::finance::setup::starter_chart;
use core_lib::firm_templates::{self, Template, TemplateAccount, TemplateInput};
use proptest::prelude::*;
use rust_decimal::Decimal;
use uuid::Uuid;

const KINDS: [&str; 5] = ["ASSET", "LIABILITY", "EQUITY", "REVENUE", "EXPENSE"];

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

// ---------------------------------------------------------------------------
// Property 12
// ---------------------------------------------------------------------------

/// The chart every workspace was seeded with before charts became data.
fn historical(business_type: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    let mut accounts = vec![
        ("1000", "Cash", "ASSET"),
        ("1100", "Accounts receivable", "ASSET"),
        ("1200", "Bank", "ASSET"),
        ("1400", "Recoverable tax", "ASSET"),
        ("2000", "Accounts payable", "LIABILITY"),
        ("2100", "Tax payable", "LIABILITY"),
        ("3000", "Owner equity", "EQUITY"),
        ("4000", "Sales revenue", "REVENUE"),
        ("6000", "Operating expenses", "EXPENSE"),
    ];
    if business_type == "retail" {
        accounts.extend([
            ("1300", "Inventory", "ASSET"),
            ("5000", "Cost of goods sold", "EXPENSE"),
            ("6100", "Inventory adjustment", "EXPENSE"),
        ]);
    }
    accounts.sort();
    accounts
}

fn collect_suggested(value: &serde_json::Value, out: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, inner) in map {
                if key == "suggested_number" {
                    if let Some(number) = inner.as_str() {
                        out.insert(number.to_string());
                    }
                }
                collect_suggested(inner, out);
            }
        }
        serde_json::Value::Array(items) => {
            for inner in items {
                collect_suggested(inner, out);
            }
        }
        _ => {}
    }
}

/// Every account number a bundled tax pack would create.
fn tax_pack_numbers() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for text in [
        include_str!("../src/tax/packs/in-gst.json"),
        include_str!("../src/tax/packs/eu-vat.json"),
        include_str!("../src/tax/packs/uk-vat.json"),
        include_str!("../src/tax/packs/gcc-vat.json"),
        include_str!("../src/tax/packs/au-nz-gst.json"),
        include_str!("../src/tax/packs/us-sales-tax.json"),
    ] {
        let value: serde_json::Value = serde_json::from_str(text).expect("tax pack json");
        collect_suggested(&value, &mut out);
    }
    assert!(
        out.contains("2110"),
        "the walk found the India GST accounts"
    );
    out
}

proptest! {
    #![proptest_config(config(256))]

    /// Property 12: starter charts are supersets without collisions. For
    /// every country code and business type, the seeded chart contains the
    /// chart workspaces have always started with, with identical numbers,
    /// names and types; a country without a file gets exactly that chart; no
    /// number repeats; no account a country adds takes a number a bundled tax
    /// pack would create, or a number workspace defaults use for an advance
    /// account; and the same inputs always give the same chart.
    /// Validates: Requirements 3.1, 3.2, 3.5.
    #[test]
    fn p12_starter_charts_are_supersets_without_collisions(
        country in prop_oneof![
            Just("IN".to_string()),
            Just("in".to_string()),
            "[A-Z]{2}",
        ],
        business_type in prop_oneof![Just("service"), Just("retail")],
    ) {
        let seeded = charts::starter_accounts(&country, business_type);
        let numbers: Vec<&str> = seeded.iter().map(|a| a.number.as_str()).collect();
        let distinct: BTreeSet<&str> = numbers.iter().copied().collect();
        prop_assert_eq!(numbers.len(), distinct.len(), "a number repeats");
        let mut sorted = numbers.clone();
        sorted.sort();
        prop_assert_eq!(&numbers, &sorted, "ordered by number");

        let base = historical(business_type);
        for (number, name, kind) in &base {
            let found = seeded.iter().find(|a| a.number == *number);
            prop_assert!(found.is_some(), "{} is missing", number);
            let found = found.unwrap();
            prop_assert_eq!(found.name.as_str(), *name);
            prop_assert_eq!(found.kind.as_str(), *kind);
        }
        let india = country.eq_ignore_ascii_case("IN");
        if !india {
            prop_assert_eq!(
                seeded.len(), base.len(),
                "a country without a file gets the generic chart"
            );
        }
        let taken = tax_pack_numbers();
        for account in &seeded {
            prop_assert!(AccountType::parse(&account.kind).is_some());
            if base.iter().any(|(n, ..)| *n == account.number) {
                continue;
            }
            prop_assert!(india, "only India adds accounts");
            prop_assert!(
                !taken.contains(&account.number),
                "{} belongs to a tax pack", account.number
            );
            prop_assert!(
                account.number != "1450" && account.number != "2200",
                "{} is where workspace defaults put an advance account", account.number
            );
        }
        prop_assert_eq!(seeded, charts::starter_accounts(&country, business_type));
    }
}

// ---------------------------------------------------------------------------
// Property 13
// ---------------------------------------------------------------------------

/// A small chart of the workspace's own accounts.
fn own_chart() -> impl Strategy<Value = Vec<ExistingAccount>> {
    prop::collection::btree_map(
        7000u32..7012,
        ("[A-Za-z]{1,8}", 0usize..5, any::<bool>(), any::<bool>()),
        0..6,
    )
    .prop_map(|accounts| {
        accounts
            .into_iter()
            .map(
                |(number, (name, kind, has_postings, in_use))| ExistingAccount {
                    id: Uuid::from_u128(u128::from(number)),
                    number: number.to_string(),
                    name,
                    kind: KINDS[kind].to_string(),
                    parent: None,
                    has_postings,
                    in_use,
                },
            )
            .collect()
    })
}

/// A chart that shares numbers with the starter charts, some of them renamed
/// and retyped, some posted to and some in use, beside accounts of its own.
fn workspace_chart() -> impl Strategy<Value = Vec<ExistingAccount>> {
    let shared = prop::collection::btree_map(
        prop::sample::select(vec![
            "1000", "1010", "1100", "1200", "1300", "1400", "2000", "2100", "3000", "3900", "4000",
            "5000", "6000", "6100", "6400",
        ]),
        (
            prop_oneof![Just(None), "[A-Za-z ]{1,12}".prop_map(Some)],
            0usize..5,
            any::<bool>(),
            any::<bool>(),
        ),
        0..10,
    );
    (shared, own_chart()).prop_map(|(shared, mut own)| {
        for (number, (name, kind, has_postings, in_use)) in shared {
            let starter = charts::chart_for("IN")
                .accounts
                .iter()
                .find(|a| a.number == number)
                .expect("a starter number");
            own.push(ExistingAccount {
                id: Uuid::new_v4(),
                number: number.to_string(),
                // `None`: exactly the starter's own account.
                kind: if name.is_some() {
                    KINDS[kind].to_string()
                } else {
                    starter.kind.clone()
                },
                name: name.unwrap_or_else(|| starter.name.clone()),
                parent: None,
                has_postings,
                in_use,
            });
        }
        own.sort_by(|a, b| a.number.cmp(&b.number));
        own
    })
}

proptest! {
    #![proptest_config(config(256))]

    /// Property 13: the starter chart on request only adds, and never
    /// overwrites an account with entries. For any existing chart (accounts
    /// renamed, retyped, posted to, mapped to a role), any country and
    /// business type, and either mode: the chart always applies; every account
    /// with entries, and every account used for posting, is exactly as it was;
    /// without `replace_unused` every existing account is exactly as it was;
    /// no account disappears; afterwards every starter number exists; and
    /// applying the same chart again changes nothing.
    /// Validates: Requirements 3.1, 3.4.
    #[test]
    fn p13_the_starter_chart_never_overwrites_an_account_with_entries(
        existing in workspace_chart(),
        country in prop_oneof![Just("IN"), Just("US")],
        business_type in prop_oneof![Just("service"), Just("retail")],
        replace_unused in any::<bool>(),
    ) {
        let policy = starter_chart::policy(replace_unused);
        let wanted = starter_chart::rows(country, business_type);
        let planned = chart_plan::plan(&wanted, &existing, policy);
        prop_assert!(chart_plan::can_apply(&planned), "a starter chart always applies");
        let result = after(&planned, &existing);

        for before in &existing {
            let now = result.iter().find(|a| a.number == before.number);
            prop_assert!(now.is_some(), "{} disappeared", before.number);
            if before.has_postings || before.in_use || !replace_unused {
                prop_assert_eq!(now.unwrap(), before, "{} was changed", &before.number);
            }
        }
        for row in &wanted {
            let now = result.iter().find(|a| a.number == row.number);
            prop_assert!(now.is_some(), "{} was not added", &row.number);
            let now = now.unwrap();
            let was = existing.iter().find(|a| a.number == row.number);
            let untouchable = was.is_some_and(|a| a.has_postings || a.in_use);
            if was.is_none() || (replace_unused && !untouchable) {
                prop_assert_eq!(&now.name, &row.name);
                prop_assert_eq!(&now.kind, &row.kind);
            }
        }
        let created = planned.iter().filter(|r| r.action == Action::Create).count();
        prop_assert_eq!(result.len(), existing.len() + created);

        let again = chart_plan::plan(&wanted, &result, policy);
        prop_assert!(
            again.iter().all(|r| matches!(r.action, Action::Unchanged | Action::Keep)),
            "a second apply would write"
        );
        prop_assert_eq!(after(&again, &result), result);
    }
}

// ---------------------------------------------------------------------------
// Property 14
// ---------------------------------------------------------------------------

/// A chart whose codes the generated files often name: some accounts posted
/// to, some used for posting, some grouped under another of the same type.
fn grouped_chart() -> impl Strategy<Value = Vec<ExistingAccount>> {
    prop::collection::btree_map(
        100u32..112,
        (
            "[A-Za-z]{1,8}",
            0usize..5,
            any::<bool>(),
            any::<bool>(),
            proptest::option::of(100u32..112),
        ),
        0..9,
    )
    .prop_map(|accounts| {
        let kinds: BTreeMap<u32, usize> = accounts.iter().map(|(n, v)| (*n, v.1)).collect();
        accounts
            .into_iter()
            .map(
                |(number, (name, kind, has_postings, in_use, parent))| ExistingAccount {
                    id: Uuid::from_u128(u128::from(number)),
                    number: number.to_string(),
                    name,
                    kind: KINDS[kind].to_string(),
                    // A lower code of the same type: a sound forest.
                    parent: parent
                        .filter(|p| *p < number && kinds.get(p) == Some(&kind))
                        .map(|p| p.to_string()),
                    has_postings,
                    in_use,
                },
            )
            .collect()
    })
}

/// A file as a person would prepare it, mistakes included. `row` is the
/// spreadsheet row: the header is row 1.
fn chart_file() -> impl Strategy<Value = (Vec<ChartRow>, bool)> {
    let cell = (
        100u32..114,
        "[A-Za-z][A-Za-z ,\"']{0,8}[A-Za-z]",
        prop::sample::select(vec![
            "Asset",
            "assets",
            "LIABILITY",
            "Equity",
            "Income",
            "expense",
            "Bogus",
            "",
        ]),
        proptest::option::of(100u32..114),
    );
    (prop::collection::vec(cell, 1..9), any::<bool>()).prop_map(|(cells, parents)| {
        let rows = cells
            .into_iter()
            .enumerate()
            .map(|(index, (code, name, kind, parent))| ChartRow {
                row: index + 2,
                number: code.to_string(),
                name,
                kind: kind.to_string(),
                parent: parents.then(|| parent.map(|p| p.to_string())),
            })
            .collect();
        (rows, parents)
    })
}

fn csv_cell(value: &str) -> String {
    if value.contains([',', '"', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn to_csv(rows: &[ChartRow], parents: bool) -> String {
    let mut text = String::from(if parents {
        "Code,Name,Type,Parent\r\n"
    } else {
        "Code,Name,Type\r\n"
    });
    for row in rows {
        let mut cells = vec![
            csv_cell(&row.number),
            csv_cell(&row.name),
            csv_cell(&row.kind),
        ];
        if parents {
            cells.push(csv_cell(
                row.parent.clone().flatten().as_deref().unwrap_or(""),
            ));
        }
        text.push_str(&cells.join(","));
        text.push_str("\r\n");
    }
    text
}

/// Whether following parents from any account comes back to it.
fn has_loop(chart: &[ExistingAccount]) -> bool {
    let parent: BTreeMap<&str, Option<&str>> = chart
        .iter()
        .map(|a| (a.number.as_str(), a.parent.as_deref()))
        .collect();
    chart.iter().any(|start| {
        let mut cursor = start.parent.as_deref();
        let mut steps = 0;
        while let Some(next) = cursor {
            if next == start.number || steps > chart.len() {
                return true;
            }
            steps += 1;
            cursor = parent.get(next).copied().flatten();
        }
        false
    })
}

proptest! {
    #![proptest_config(config(256))]

    /// Property 14: chart import is previewed truthfully. For any chart and
    /// any file (repeated codes, unknown types, missing and looping parents,
    /// parents of another type, accounts with entries): the plan and its
    /// digest are deterministic; the file read back from its CSV text gives
    /// the same rows; a code on more than one row and an unknown type each
    /// make their rows invalid with the reason on the row; no update changes
    /// the type of an account with entries or one used for posting; and when
    /// no row is invalid, applying the plan gives a chart with no loop of
    /// parents and no child of another type than its parent, loses no
    /// account, leaves accounts the file does not name untouched, and
    /// planning the same file again finds nothing to write.
    /// Validates: Requirements 4.1, 4.2, 4.3, 4.4.
    #[test]
    fn p14_chart_import_is_previewed_truthfully(
        existing in grouped_chart(),
        (rows, parents) in chart_file(),
    ) {
        let planned = chart_plan::plan(&rows, &existing, Policy::Import);
        prop_assert_eq!(&planned, &chart_plan::plan(&rows, &existing, Policy::Import));
        prop_assert_eq!(
            chart_plan::digest(&planned),
            chart_plan::digest(&chart_plan::plan(&rows, &existing, Policy::Import))
        );
        prop_assert_eq!(planned.len(), rows.len());

        let parsed = parse_csv(&to_csv(&rows, parents));
        prop_assert!(parsed.is_ok(), "{:?}", parsed);
        let parsed = parsed.unwrap();
        prop_assert_eq!(&parsed.rows, &rows);

        let mut by_code: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (index, row) in rows.iter().enumerate() {
            by_code.entry(row.number.as_str()).or_default().push(index);
        }
        for (index, row) in planned.iter().enumerate() {
            if by_code[rows[index].number.as_str()].len() > 1 {
                prop_assert_eq!(row.action, Action::Invalid);
                prop_assert!(row.messages.iter().any(|m| m.contains("is also on row")), "{:?}", row.messages);
            }
            if row.kind.is_none() {
                prop_assert_eq!(row.action, Action::Invalid);
                prop_assert!(
                    row.messages.iter().any(|m| m.contains("type")),
                    "{:?}", row.messages
                );
            }
            prop_assert_eq!(row.action == Action::Invalid, !row.messages.is_empty());
            prop_assert_ne!(row.action, Action::Keep, "an import never silently keeps");
            if row.action == Action::Update {
                let account = existing.iter().find(|a| a.number == row.number).unwrap();
                prop_assert!(!row.changes.is_empty());
                if account.has_postings || account.in_use {
                    prop_assert!(!row.changes.contains(&"type"), "{} was retyped", row.number);
                }
            }
        }

        if chart_plan::can_apply(&planned) {
            let result = after(&planned, &existing);
            prop_assert!(!has_loop(&result), "a loop of parents was written");
            for account in &result {
                if let Some(parent) = &account.parent {
                    let above = result.iter().find(|a| &a.number == parent);
                    prop_assert!(above.is_some(), "{} has no parent {}", account.number, parent);
                    prop_assert_eq!(&above.unwrap().kind, &account.kind);
                }
            }
            for before in &existing {
                let now = result.iter().find(|a| a.number == before.number);
                prop_assert!(now.is_some(), "{} disappeared", before.number);
                let now = now.unwrap();
                if before.has_postings || before.in_use {
                    prop_assert_eq!(&now.kind, &before.kind);
                }
                if !by_code.contains_key(before.number.as_str()) {
                    prop_assert_eq!(now, before);
                }
            }
            let again = chart_plan::plan(&rows, &result, Policy::Import);
            prop_assert!(
                again.iter().all(|r| r.action == Action::Unchanged),
                "a second import would write: {:?}",
                again.iter().filter(|r| r.action != Action::Unchanged).collect::<Vec<_>>()
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Property 15
// ---------------------------------------------------------------------------

const RECEIVABLES: &str = "1100";
const PAYABLES: &str = "2000";
const OPENING: &str = "3900";
/// The account a generated batch is balanced on.
const PLUG: &str = "3100";
const OTHERS: [&str; 7] = ["1000", "1200", "1500", "3000", "4000", "6000", OPENING];

fn money(ten_thousandths: i64) -> Decimal {
    Decimal::new(ten_thousandths, 4)
}

fn signed_line(number: &str, net: i64) -> BalanceLine {
    BalanceLine {
        account_number: number.to_string(),
        debit: money(net.max(0)),
        credit: money((-net).max(0)),
    }
}

fn opening_books(parties: &[Uuid]) -> Books {
    let numbers = OTHERS.iter().copied().chain([RECEIVABLES, PAYABLES, PLUG]);
    Books {
        accounts: numbers
            .map(|number| ChartAccount {
                id: Uuid::new_v4(),
                number: number.to_string(),
                name: format!("Account {number}"),
                active: true,
            })
            .collect(),
        receivable_control: Some(RECEIVABLES.to_string()),
        payable_control: Some(PAYABLES.to_string()),
        clearing: OPENING.to_string(),
        known_parties: parties.iter().copied().collect(),
        period_open: Some(true),
    }
}

/// A batch built to balance and reconcile: other accounts at any balance, the
/// control accounts at the totals of their items, the rest on one account.
fn sound_batch() -> impl Strategy<Value = (OpeningInput, Vec<Uuid>)> {
    let items = || prop::collection::vec((0usize..3, 1i64..=5_000_000_000, 0i64..400), 0..5);
    let others = prop::collection::btree_map(
        prop::sample::select(OTHERS.to_vec()),
        (1i64..=9_000_000_000, any::<bool>()),
        0..6,
    );
    (others, items(), items()).prop_map(|(others, receivables, payables)| {
        let parties: Vec<Uuid> = (0..3).map(|_| Uuid::new_v4()).collect();
        let as_of = chrono::NaiveDate::from_ymd_opt(2026, 4, 1).unwrap();
        let item = |index: usize, (party, amount, age): (usize, i64, i64)| OpenItem {
            party_id: parties[party],
            reference: format!("OLD-{index}"),
            document_date: as_of - chrono::Duration::days(age),
            due_date: as_of - chrono::Duration::days(age) + chrono::Duration::days(30),
            amount: money(amount),
        };
        let owed: i64 = receivables.iter().map(|r| r.1).sum();
        let owing: i64 = payables.iter().map(|p| p.1).sum();
        let mut nets: Vec<(String, i64)> = others
            .into_iter()
            .map(|(number, (amount, debit))| {
                (number.to_string(), if debit { amount } else { -amount })
            })
            .collect();
        if owed > 0 {
            nets.push((RECEIVABLES.to_string(), owed));
        }
        if owing > 0 {
            nets.push((PAYABLES.to_string(), -owing));
        }
        let gap: i64 = nets.iter().map(|(_, net)| net).sum();
        if gap != 0 {
            nets.push((PLUG.to_string(), -gap));
        }
        if nets.is_empty() {
            nets.push(("1200".to_string(), 10_000));
            nets.push((PLUG.to_string(), -10_000));
        }
        let input = OpeningInput {
            as_of_date: as_of,
            lines: nets
                .iter()
                .map(|(number, net)| signed_line(number, *net))
                .collect(),
            receivables: receivables
                .into_iter()
                .enumerate()
                .map(|(i, r)| item(i, r))
                .collect(),
            payables: payables
                .into_iter()
                .enumerate()
                .map(|(i, p)| item(i, p))
                .collect(),
        };
        (input, parties)
    })
}

proptest! {
    #![proptest_config(config(256))]

    /// Property 15: an opening batch that passes its checks balances. For any
    /// batch built to balance and reconcile: the checks pass, and give the
    /// same answer twice; the opening journal's debits equal its credits and
    /// no line has both; with what issuing the documents posts, every account
    /// carries exactly the balance entered, so the control accounts equal the
    /// totals of their open items and the opening balance account is where it
    /// was; and changing any one line or item by any amount makes the checks
    /// name the trial balance or the control account.
    /// Validates: Requirements 5.1, 5.2, 5.3.
    #[test]
    fn p15_an_opening_batch_that_passes_its_checks_balances(
        (input, parties) in sound_batch(),
        pick in any::<prop::sample::Index>(),
        delta in prop_oneof![1i64..=1_000_000, -1_000_000i64..=-1],
    ) {
        let books = opening_books(&parties);
        let checked = opening::check(&input, &books);
        prop_assert_eq!(&checked.problems, &Vec::<String>::new());
        prop_assert_eq!(&checked, &opening::check(&input, &books));
        prop_assert_eq!(checked.totals.debit, checked.totals.credit);
        prop_assert_eq!(checked.totals.receivables, checked.totals.receivable_control);
        prop_assert_eq!(checked.totals.payables, checked.totals.payable_control);

        let journal = opening::journal_lines(&input, &books);
        let debits: Decimal = journal.iter().map(|l| l.debit).sum();
        let credits: Decimal = journal.iter().map(|l| l.credit).sum();
        prop_assert_eq!(debits, credits, "the opening journal does not balance");
        for line in &journal {
            prop_assert!(line.debit.is_zero() != line.credit.is_zero());
            prop_assert!(line.account_number != RECEIVABLES && line.account_number != PAYABLES,
                "a control account is posted by its documents, not the journal");
        }

        let entered: BTreeMap<String, Decimal> = input
            .lines
            .iter()
            .map(|l| (l.account_number.clone(), l.debit - l.credit))
            .collect();
        prop_assert_eq!(&opening::resulting_balances(&input, &books), &entered);
        let owed: Decimal = input.receivables.iter().map(|i| i.amount).sum();
        let owing: Decimal = input.payables.iter().map(|i| i.amount).sum();
        prop_assert_eq!(entered.get(RECEIVABLES).copied().unwrap_or_default(), owed);
        prop_assert_eq!(entered.get(PAYABLES).copied().unwrap_or_default(), -owing);

        // Break one figure.
        let mut broken = input.clone();
        let figures = broken.lines.len() + broken.receivables.len() + broken.payables.len();
        let at = pick.index(figures);
        let wanted = if at < broken.lines.len() {
            let line = &mut broken.lines[at];
            let net = line.debit - line.credit + money(delta);
            line.debit = net.max(Decimal::ZERO);
            line.credit = (-net).max(Decimal::ZERO);
            "The trial balance is out by"
        } else {
            let at = at - broken.lines.len();
            let item = if at < broken.receivables.len() {
                &mut broken.receivables[at]
            } else {
                &mut broken.payables[at - input.receivables.len()]
            };
            item.amount += money(delta.abs());
            "add up to"
        };
        let problems = opening::check(&broken, &books).problems;
        prop_assert!(
            problems.iter().any(|p| p.contains(wanted) || p.contains("enter an amount")),
            "{:?}", problems
        );
    }
}

// ---------------------------------------------------------------------------
// Property 17
// ---------------------------------------------------------------------------

fn maybe_text() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        Just(None),
        Just(Some(String::new())),
        Just(Some("  ".to_string())),
        "[A-Za-z]{1,6}".prop_map(Some),
    ]
}

fn facts() -> impl Strategy<Value = Facts> {
    (
        (maybe_text(), maybe_text(), maybe_text()),
        0i64..3,
        0i64..3,
        proptest::option::of(Just("2026-04-01".to_string())),
        any::<bool>(),
        0i64..3,
        0i64..3,
    )
        .prop_map(
            |(
                (legal_name, country, base_currency),
                accounts,
                tax_registrations,
                opening_as_of,
                has_own_entries,
                bank_accounts,
                documents,
            )| Facts {
                legal_name,
                country,
                base_currency,
                accounts,
                tax_registrations,
                opening_as_of,
                has_own_entries,
                bank_accounts,
                documents,
            },
        )
}

proptest! {
    #![proptest_config(config(512))]

    /// Property 17: the setup checklist is a function of the books. For any
    /// facts and any choice of steps not needed: the six items come in their
    /// fixed order; each is done exactly when its rule holds (company details
    /// all present; a chart; a registration or a waiver; a posted batch, or
    /// entries of the books' own, or a waiver; a bank account or a waiver; a
    /// document); a reason is given only on an item done without its record,
    /// `skipped` only for opening balances; a waiver never touches the three
    /// items that cannot be waived; the same facts and choices always give
    /// the same list; and the Needs you rows are exactly the open items.
    /// Validates: Requirements 6.1, 6.2, 6.3, 6.4.
    #[test]
    fn p17_the_setup_checklist_is_a_function_of_the_books(
        facts in facts(),
        waived in prop::collection::btree_set(
            prop::sample::select(checklist::OPTIONAL.to_vec()), 0..=3),
    ) {
        let not_needed: BTreeSet<String> = waived.iter().map(|s| s.to_string()).collect();
        let items = checklist::derive(&facts, &not_needed);
        prop_assert_eq!(&items, &checklist::derive(&facts, &not_needed));
        let keys: Vec<&str> = items.iter().map(|i| i.key).collect();
        prop_assert_eq!(keys, checklist::KEYS.to_vec());

        let filled = |v: &Option<String>| v.as_deref().is_some_and(|t| !t.trim().is_empty());
        let waived = |key: &str| not_needed.contains(key);
        let posted = facts.opening_as_of.is_some();
        let expected: [(bool, Option<&str>); 6] = [
            (
                filled(&facts.legal_name) && filled(&facts.country) && filled(&facts.base_currency),
                None,
            ),
            (facts.accounts > 0, None),
            (
                facts.tax_registrations > 0 || waived(checklist::TAX_REGISTRATION),
                (facts.tax_registrations == 0).then_some("not_needed"),
            ),
            (
                posted || facts.has_own_entries || waived(checklist::OPENING_BALANCES),
                if posted {
                    None
                } else if facts.has_own_entries {
                    Some("skipped")
                } else {
                    Some("not_needed")
                },
            ),
            (
                facts.bank_accounts > 0 || waived(checklist::BANK_ACCOUNT),
                (facts.bank_accounts == 0).then_some("not_needed"),
            ),
            (facts.documents > 0, None),
        ];
        for (item, (done, reason)) in items.iter().zip(expected) {
            prop_assert_eq!(item.state == State::Done, done, "{}", item.key);
            prop_assert_eq!(item.reason, if done { reason } else { None }, "{}", item.key);
            prop_assert!(!item.title.is_empty() && !item.detail.is_empty() && !item.href_kind.is_empty());
        }

        // Waiving everything never completes the three that cannot be waived.
        let all: BTreeSet<String> = checklist::OPTIONAL.iter().map(|s| s.to_string()).collect();
        let waived_all = checklist::derive(&facts, &all);
        for index in [0, 1, 5] {
            prop_assert_eq!(waived_all[index].state, checklist::derive(&facts, &BTreeSet::new())[index].state);
        }

        let needs: Vec<String> = items
            .iter()
            .filter(|i| i.state == State::Open)
            .map(|i| i.to_need(None)["key"].as_str().unwrap().to_string())
            .collect();
        let open: Vec<String> = items
            .iter()
            .filter(|i| i.state == State::Open)
            .map(|i| format!("setup:{}", i.key))
            .collect();
        prop_assert_eq!(needs, open);
        for item in &items {
            let json = item.to_json();
            prop_assert_eq!(json["state"].as_str(), Some(item.state.as_str()));
            prop_assert_eq!(json["open"]["href_kind"].as_str(), Some(item.href_kind));
        }
    }
}

// ---------------------------------------------------------------------------
// Property 29
// ---------------------------------------------------------------------------

/// A sound template chart: unique codes, known types, each parent a lower
/// code of the same type.
fn template_accounts() -> impl Strategy<Value = Vec<TemplateAccount>> {
    prop::collection::btree_map(
        100u32..114,
        (
            "[A-Za-z][A-Za-z ]{0,8}[A-Za-z]",
            0usize..5,
            proptest::option::of(100u32..114),
        ),
        1..9,
    )
    .prop_map(|accounts| {
        let kinds: BTreeMap<u32, usize> = accounts.iter().map(|(n, v)| (*n, v.1)).collect();
        accounts
            .into_iter()
            .map(|(code, (name, kind, parent))| TemplateAccount {
                code: code.to_string(),
                name,
                kind: KINDS[kind].to_string(),
                parent: parent
                    .filter(|p| *p < code && kinds.get(p) == Some(&kind))
                    .map(|p| p.to_string()),
            })
            .collect()
    })
}

proptest! {
    #![proptest_config(config(256))]

    /// Property 29: a template only brings unused accounts in line. A sound
    /// template is accepted as it is and plans against an empty chart with
    /// nothing invalid. Applied to any workspace chart, whenever it fits:
    /// every account with entries or used for posting is exactly as it was;
    /// no account is lost; every other template account has the template's
    /// name, type and parent; and applying it again finds nothing to write.
    /// When it does not fit, the rows that do not say why and nothing would
    /// be written.
    /// Validates: Requirements 11.1, 11.3.
    #[test]
    fn p29_a_template_only_brings_unused_accounts_in_line(
        existing in grouped_chart(),
        accounts in template_accounts(),
    ) {
        let saved = firm_templates::checked(TemplateInput {
            name: "Trading company".to_string(),
            description: String::new(),
            accounts: accounts.clone(),
            not_needed: vec![],
        });
        prop_assert!(saved.is_ok(), "{:?}", saved.err().map(|e| e.to_string()));
        let saved = saved.unwrap();
        prop_assert_eq!(&saved.accounts, &accounts);
        let template = Template {
            id: Uuid::new_v4(),
            firm_id: Uuid::new_v4(),
            name: saved.name.clone(),
            version: 1,
            accounts: saved.accounts,
            not_needed: BTreeSet::new(),
        };
        let rows = template.rows();
        prop_assert!(chart_plan::can_apply(&chart_plan::plan(&rows, &[], Policy::Import)));

        let planned = chart_plan::plan(&rows, &existing, Policy::ReplaceUnused);
        if !chart_plan::can_apply(&planned) {
            for row in planned.iter().filter(|r| r.action == Action::Invalid) {
                prop_assert!(!row.messages.is_empty());
            }
            return Ok(());
        }
        let result = after(&planned, &existing);
        for before in &existing {
            let now = result.iter().find(|a| a.number == before.number);
            prop_assert!(now.is_some(), "{} disappeared", before.number);
            if before.has_postings || before.in_use {
                prop_assert_eq!(now.unwrap(), before, "{} was changed", &before.number);
            }
        }
        for account in &template.accounts {
            let was = existing.iter().find(|a| a.number == account.code);
            if was.is_some_and(|a| a.has_postings || a.in_use) {
                continue;
            }
            let now = result.iter().find(|a| a.number == account.code).unwrap();
            prop_assert_eq!(&now.name, &account.name);
            prop_assert_eq!(&now.kind, &account.kind);
            prop_assert_eq!(&now.parent, &account.parent);
        }
        let again = chart_plan::plan(&rows, &result, Policy::ReplaceUnused);
        prop_assert!(
            again.iter().all(|r| matches!(r.action, Action::Unchanged | Action::Keep)),
            "a second apply would write"
        );
    }
}
