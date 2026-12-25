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

use std::collections::BTreeSet;

use core_lib::accounting::charts;
use core_lib::accounting::AccountType;
use core_lib::finance::accounts::chart_plan::{self, after, Action, ExistingAccount};
use core_lib::finance::setup::starter_chart;
use proptest::prelude::*;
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
