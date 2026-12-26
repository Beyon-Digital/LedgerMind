//! Database-backed proofs for client onboarding (spec
//! `.kiro/specs/suite-payments-onboarding-workbench/`, stream 5): the country
//! starter chart, chart import, opening balances, the setup checklist and a
//! firm's templates, each through the mounted routes.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=127.0.0.1 LEDGERMIND_TEST_PG_PORT=55461 \
//! LEDGERMIND_TEST_PG_USER=postgres LEDGERMIND_TEST_PG_PASSWORD=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test onboarding_db
//! ```
//!
//! With the host unset every database test prints a notice and passes. The
//! properties that need no database are in `onboarding_props.rs`; Properties
//! 16 and 28 are driven here by proptest over one workspace each.

#[path = "support/onboarding_world.rs"]
mod world;

use std::collections::{BTreeMap, BTreeSet};

use core_lib::firm_templates::{self, TemplateAccount, TemplateError, TemplateInput};
use core_lib::firms::{self, LinkKind};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use rust_decimal::Decimal;
use serde_json::{json, Value};
use uuid::Uuid;
use world::{id, today, token_with, world, World};

// ---------------------------------------------------------------------------
// S6: country starter chart
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_india_workspace_starts_with_the_india_chart() {
    let Some(world) = world("IN", "service").await else {
        return;
    };
    let numbers = world.numbers().await;
    for number in [
        "1000", "1100", "1200", "1400", "2000", "2100", "3000", "4000", "6000",
    ] {
        assert!(
            numbers.contains(&number.to_string()),
            "{number}: {numbers:?}"
        );
    }
    for number in ["1010", "1990", "2400", "3900", "4400", "6400", "6950"] {
        assert!(
            numbers.contains(&number.to_string()),
            "{number}: {numbers:?}"
        );
    }
    assert!(
        !numbers.contains(&"1300".to_string()),
        "inventory is retail only"
    );
    assert_eq!(
        world.account("3900").await["account_name"],
        "Opening balance equity"
    );
    // The workspace still trades with no setup: every posting role is mapped.
    let roles = world
        .sql("SELECT account_role FROM account_role_mappings ORDER BY account_role")
        .await;
    assert_eq!(roles.len(), 8, "{roles:?}");
    world.finish().await;
}

#[tokio::test]
async fn another_country_starts_with_the_generic_chart() {
    let Some(world) = world("US", "retail").await else {
        return;
    };
    // The generic chart, plus the two advance accounts workspace defaults add.
    assert_eq!(
        world.numbers().await,
        vec![
            "1000", "1100", "1200", "1300", "1400", "1450", "2000", "2100", "2200", "3000", "4000",
            "5000", "6000", "6100"
        ]
    );
    world.finish().await;
}

#[tokio::test]
async fn the_starter_chart_on_request_adds_what_is_missing_and_keeps_what_is_used() {
    let Some(world) = world("US", "service").await else {
        return;
    };
    // The owner renamed two accounts; one of them has entries.
    world
        .exec(
            "UPDATE chart_of_accounts SET account_name = 'Till' WHERE account_number = '1000'; \
             UPDATE chart_of_accounts SET account_name = 'Capital' WHERE account_number = '3000'",
        )
        .await;
    world.journal("1000", "4000", "250.0000").await;
    let before = world.chart().await;

    // The preview writes nothing and says what would happen.
    let preview = world.read("setup/starter_chart?country=IN").await;
    assert_eq!(preview["chart"], "in");
    assert_eq!(preview["counts"]["create"], 25, "{preview}");
    assert_eq!(preview["counts"]["keep"], 2, "{preview}");
    assert_eq!(world.chart().await, before);
    let kept: Vec<&Value> = preview["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["action"] == "keep")
        .collect();
    assert_eq!(
        kept[0]["messages"][0],
        "Account 1000 is already in your chart as \"Till\" (Asset). It is left as it is."
    );

    // Adding only: both renamed accounts stay.
    let result = world
        .command("setup.chart.apply_starter", json!({"country": "IN"}))
        .await;
    assert_eq!(result["created"].as_array().unwrap().len(), 25, "{result}");
    assert_eq!(result["updated"].as_array().unwrap().len(), 0);
    assert_eq!(result["kept"], 2);
    assert_eq!(world.account("1000").await["account_name"], "Till");
    assert_eq!(world.account("3000").await["account_name"], "Capital");
    assert_eq!(world.account("6400").await["account_name"], "Bank charges");

    // Replacing unused accounts: the one with entries still stays.
    let result = world
        .command(
            "setup.chart.apply_starter",
            json!({"country": "IN", "replace_unused": true}),
        )
        .await;
    assert_eq!(result["updated"], json!(["3000"]), "{result}");
    assert_eq!(result["created"].as_array().unwrap().len(), 0);
    assert_eq!(world.account("3000").await["account_name"], "Owner equity");
    assert_eq!(world.account("1000").await["account_name"], "Till");
    assert_eq!(
        result["kept_rows"][0]["messages"][0],
        "Account 1000 is already in your chart as \"Till\" (Asset). It has entries, so it is \
         left as it is."
    );

    // Again: nothing to do.
    let after = world.chart().await;
    let result = world
        .command(
            "setup.chart.apply_starter",
            json!({"country": "IN", "replace_unused": true}),
        )
        .await;
    assert_eq!(result["created"].as_array().unwrap().len(), 0);
    assert_eq!(result["updated"].as_array().unwrap().len(), 0);
    assert_eq!(world.chart().await, after);

    // The workspace's own country is the default, and a bad code is refused.
    let own = world.read("setup/starter_chart").await;
    assert_eq!(own["chart"], "generic");
    assert_eq!(own["country"], "US");
    let reason = world
        .refused("setup.chart.apply_starter", json!({"country": "India"}))
        .await;
    assert_eq!(reason, "country:two_letter_code_required");
    world.finish().await;
}

// ---------------------------------------------------------------------------
// S7: chart import
// ---------------------------------------------------------------------------

fn messages(preview: &Value, row: u64) -> Vec<String> {
    preview["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["row"] == row)
        .unwrap_or_else(|| panic!("row {row} in {preview}"))["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_chart_csv_is_previewed_then_imported_whole_or_not_at_all() {
    let Some(world) = world("US", "service").await else {
        return;
    };
    world.journal("1000", "4000", "100.0000").await;
    let before = world.chart().await;

    // A file with every kind of mistake: each is said on its row, in words.
    let bad = "Code,Name,Type,Parent\n\
               1000,Cash,Expense,\n\
               1500,Deposits,Asset,1000\n\
               1500,Deposits again,Asset,\n\
               7000,Other,Thing,\n\
               7100,A,Expense,7200\n\
               7200,B,Expense,7100\n";
    let preview = world
        .read_post("accounts/preview_import", json!({ "csv": bad }))
        .await;
    assert_eq!(preview["can_apply"], false, "{preview}");
    assert_eq!(preview["counts"]["invalid"], 6);
    assert_eq!(
        messages(&preview, 2),
        vec!["Account 1000 already has entries, so its type stays Asset."]
    );
    assert_eq!(messages(&preview, 3), vec!["Code 1500 is also on row 4."]);
    assert_eq!(messages(&preview, 4), vec!["Code 1500 is also on row 3."]);
    assert_eq!(
        messages(&preview, 5),
        vec!["\"Thing\" is not a type we know. Use Asset, Liability, Equity, Income or Expense."]
    );
    assert_eq!(
        messages(&preview, 6),
        vec!["Its parents form a loop: 7100 → 7200 → 7100."]
    );
    assert_eq!(
        messages(&preview, 7),
        vec!["Its parents form a loop: 7200 → 7100 → 7200."]
    );
    assert_eq!(world.chart().await, before, "a preview writes nothing");
    let reason = world
        .refused(
            "core.accounts.import_csv",
            json!({"csv": bad, "preview_digest": preview["digest"]}),
        )
        .await;
    assert_eq!(reason, "import_has_invalid_rows:6");
    assert_eq!(
        world.chart().await,
        before,
        "a refused import writes nothing"
    );

    // A sound file: two new accounts, three changes.
    let good = "Account code,Account name,Type,Parent\n\
                1000,Cash and bank,Asset,\n\
                1010,Petty cash,Asset,1000\n\
                1200,Bank,Asset,1000\n\
                6000,Running costs,Expense,\n\
                6010,Rent,Expenses,6000\n";
    let preview = world
        .read_post("accounts/preview_import", json!({ "csv": good }))
        .await;
    assert_eq!(preview["can_apply"], true, "{preview}");
    assert_eq!(preview["counts"]["create"], 2);
    assert_eq!(preview["counts"]["update"], 3);
    assert_eq!(preview["rows"][2]["changes"], json!(["parent"]));

    // The chart moves between the preview and the import: nothing is applied.
    world
        .exec(
            "UPDATE chart_of_accounts SET account_name = 'Main bank' \
             WHERE account_number = '1200'",
        )
        .await;
    let moved = world.chart().await;
    let reason = world
        .refused(
            "core.accounts.import_csv",
            json!({"csv": good, "preview_digest": preview["digest"]}),
        )
        .await;
    assert_eq!(reason, "preview_out_of_date");
    assert_eq!(world.chart().await, moved);

    let preview = world
        .read_post("accounts/preview_import", json!({ "csv": good }))
        .await;
    assert_eq!(preview["rows"][2]["changes"], json!(["name", "parent"]));
    let result = world
        .command(
            "core.accounts.import_csv",
            json!({"csv": good, "preview_digest": preview["digest"]}),
        )
        .await;
    assert_eq!(result["created"], json!(["1010", "6010"]), "{result}");
    assert_eq!(result["updated"], json!(["1000", "1200", "6000"]));
    let petty = world.account("1010").await;
    assert_eq!(
        (petty["account_type"].as_str(), petty["parent"].as_str()),
        (Some("ASSET"), Some("1000"))
    );
    let bank = world.account("1200").await;
    assert_eq!(
        (bank["account_name"].as_str(), bank["parent"].as_str()),
        (Some("Bank"), Some("1000"))
    );
    assert_eq!(world.account("1000").await["account_name"], "Cash and bank");
    assert_eq!(world.account("6010").await["account_type"], "EXPENSE");
    assert_eq!(world.account("6010").await["parent"], "6000");

    // The same file again has nothing to write.
    let after = world.chart().await;
    let again = world
        .read_post("accounts/preview_import", json!({ "csv": good }))
        .await;
    assert_eq!(again["counts"]["unchanged"], 5, "{again}");
    assert_eq!(again["has_changes"], false);
    let result = world
        .command(
            "core.accounts.import_csv",
            json!({"csv": good, "preview_digest": again["digest"]}),
        )
        .await;
    assert_eq!(result["created"], json!([]));
    assert_eq!(result["updated"], json!([]));
    assert_eq!(result["unchanged"], 5);
    assert_eq!(world.chart().await, after);

    // A file without a parent column leaves every parent where it is.
    let renamed = "Code,Name,Type\n1010,Petty cash float,Asset\n";
    let preview = world
        .read_post("accounts/preview_import", json!({ "csv": renamed }))
        .await;
    assert_eq!(preview["rows"][0]["changes"], json!(["name"]));
    world
        .command(
            "core.accounts.import_csv",
            json!({"csv": renamed, "preview_digest": preview["digest"]}),
        )
        .await;
    let petty = world.account("1010").await;
    assert_eq!(
        (petty["account_name"].as_str(), petty["parent"].as_str()),
        (Some("Petty cash float"), Some("1000"))
    );

    // A file that cannot be read says why, and has nothing to import.
    let unreadable = world
        .read_post(
            "accounts/preview_import",
            json!({ "csv": "Code,Name\n1,Cash" }),
        )
        .await;
    assert_eq!(
        unreadable["file_problems"],
        json!(["The file needs a column named Type."])
    );
    assert_eq!(unreadable["can_apply"], false);
    assert_eq!(unreadable["digest"], Value::Null);

    // Every import that wrote has a receipt; the refused ones changed nothing.
    let receipts = world
        .sql(
            "SELECT state FROM command_receipts \
             WHERE operation = 'core.accounts.import_csv' AND state = 'SUCCEEDED'",
        )
        .await;
    assert_eq!(receipts.len(), 3);
    world.finish().await;
}

// ---------------------------------------------------------------------------
// S8: opening balances
// ---------------------------------------------------------------------------

/// Receivables and payables control, the opening balance account, and the
/// account a generated batch is balanced on (the India chart).
const RECEIVABLES: &str = "1100";
const PAYABLES: &str = "2000";
const OPENING: &str = "3900";
const PLUG: &str = "3100";
const OTHERS: [&str; 9] = [
    "1000", "1200", "1500", "1700", "2400", "3000", "4200", "6000", "6200",
];

/// Ten-thousandths as money text.
fn money(ten_thousandths: i64) -> String {
    format!(
        "{}.{:04}",
        ten_thousandths / 10_000,
        ten_thousandths % 10_000
    )
}

fn dec(text: &str) -> Decimal {
    text.parse().unwrap_or_else(|_| panic!("decimal: {text}"))
}

#[derive(Debug, Clone)]
struct OldItem {
    party: usize,
    amount: i64,
    days_ago: i64,
    terms: i64,
}

/// A generated opening batch: signed balances by account (debit positive) and
/// the open items behind the two control accounts.
#[derive(Debug, Clone)]
struct Batch {
    nets: Vec<(String, i64)>,
    receivables: Vec<OldItem>,
    payables: Vec<OldItem>,
}

fn batch_strategy() -> impl Strategy<Value = Batch> {
    let item = (0usize..2, 1i64..=50_000_000, 0i64..90, 0i64..60).prop_map(
        |(party, amount, days_ago, terms)| OldItem {
            party,
            amount,
            days_ago,
            terms,
        },
    );
    let others = prop::collection::btree_map(
        prop::sample::select(OTHERS.to_vec()),
        (1i64..=90_000_000, any::<bool>()),
        0..6,
    );
    (
        others,
        prop::collection::vec(item.clone(), 0..=3),
        prop::collection::vec(item, 0..=3),
    )
        .prop_map(|(others, receivables, payables)| {
            let mut nets: Vec<(String, i64)> = others
                .into_iter()
                .map(|(number, (amount, debit))| {
                    (number.to_string(), if debit { amount } else { -amount })
                })
                .collect();
            let owed: i64 = receivables.iter().map(|i| i.amount).sum();
            let owing: i64 = payables.iter().map(|i| i.amount).sum();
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
            Batch {
                nets,
                receivables,
                payables,
            }
        })
}

/// The people a batch's open items belong to.
struct People {
    customers: Vec<Uuid>,
    suppliers: Vec<Uuid>,
}

async fn people(world: &World) -> People {
    People {
        customers: vec![
            world.party("Lumen Tea", "CUSTOMER").await,
            world.party("Northwind Stores", "CUSTOMER").await,
        ],
        suppliers: vec![
            world.party("Marigold Print", "VENDOR").await,
            world.party("Sable Freight", "VENDOR").await,
        ],
    }
}

fn days_ago(days: i64) -> chrono::NaiveDate {
    chrono::Utc::now().date_naive() - chrono::Duration::days(days)
}

fn batch_payload(batch: &Batch, people: &People, tag: &str) -> Value {
    let items = |items: &[OldItem], parties: &[Uuid], prefix: &str| -> Vec<Value> {
        items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                json!({
                    "party_id": parties[item.party],
                    "reference": format!("{prefix}-{tag}-{index}"),
                    "document_date": days_ago(item.days_ago).to_string(),
                    "due_date": (days_ago(item.days_ago) + chrono::Duration::days(item.terms))
                        .to_string(),
                    "amount": money(item.amount),
                })
            })
            .collect()
    };
    json!({
        "as_of_date": today(),
        "lines": batch.nets.iter().map(|(number, net)| json!({
            "account_number": number,
            "debit": money((*net).max(0)),
            "credit": money((-*net).max(0)),
        })).collect::<Vec<_>>(),
        "receivables": items(&batch.receivables, &people.customers, "INV"),
        "payables": items(&batch.payables, &people.suppliers, "BILL"),
    })
}

/// Reverse whatever batch is in force, so a case starts from a free book even
/// after an earlier case failed half way.
async fn free_the_book(world: &World) {
    let opening = world.read("setup/opening").await;
    if let Some(batch_id) = opening["posted"]["batch_id"].as_str() {
        world
            .command(
                "setup.opening.reverse",
                json!({"batch_id": batch_id, "reason": "Start the next case from a free book"}),
            )
            .await;
    }
}

fn runner() -> TestRunner {
    TestRunner::new(Config {
        cases: 100,
        max_shrink_iters: 8,
        failure_persistence: None,
        ..Config::default()
    })
}

async fn p28_case(world: &World, people: &People, batch: &Batch) {
    free_the_book(world).await;
    let tag = Uuid::new_v4().simple().to_string()[..8].to_string();
    let payload = batch_payload(batch, people, &tag);
    let before = world.balances().await;
    let journals_before = world.sql("SELECT id FROM book_journals").await.len();

    let key = Uuid::new_v4().to_string();
    let (status, body) = world
        .submit_keyed("setup.opening.post", &key, payload.clone())
        .await;
    assert!(status.is_success(), "{status} {body}");
    assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{body}");
    let result = body["receipt"]["result"].clone();
    let batch_id = result["batch_id"].as_str().expect("batch id").to_string();

    // Every entered account moved by exactly its entered balance, and no
    // other account moved.
    let after = world.balances().await;
    let entered: BTreeMap<&str, i64> = batch.nets.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    let numbers: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    for number in numbers {
        let moved = dec(after.get(number).map(String::as_str).unwrap_or("0"))
            - dec(before.get(number).map(String::as_str).unwrap_or("0"));
        let expected = Decimal::new(entered.get(number.as_str()).copied().unwrap_or(0), 4);
        assert_eq!(moved, expected, "account {number} moved by {moved}");
    }

    // The control accounts moved by the totals of their open items, which are
    // real open receivables and payables with their original dates.
    let owed: i64 = batch.receivables.iter().map(|i| i.amount).sum();
    let owing: i64 = batch.payables.iter().map(|i| i.amount).sum();
    let items = world
        .sql(&format!(
            "SELECT i.side, i.ordinal, i.amount::text AS amount, i.due_date::text AS due_date, \
                    i.document_date::text AS document_date, i.header_id::text AS header_id, \
                    i.open_item_id::text AS open_item_id, \
                    h.status, h.document_number, h.issue_date::text AS issue_date, \
                    h.accounting_date::text AS accounting_date, h.journal_id::text AS journal_id, \
                    COALESCE(ar.lifecycle, ap.lifecycle) AS lifecycle, \
                    COALESCE(ar.open_amount, ap.open_amount)::text AS open_amount, \
                    COALESCE(ar.original_amount, ap.original_amount)::text AS original_amount, \
                    COALESCE(ar.due_date, ap.due_date)::text AS item_due_date, \
                    (SELECT COUNT(*) FROM commercial_line_taxes t \
                      WHERE t.header_id = i.header_id) AS tax_rows \
             FROM opening_batch_items i \
             JOIN commercial_headers_v2 h ON h.header_id = i.header_id \
             LEFT JOIN ar_open_items ar ON ar.open_item_id = i.open_item_id \
             LEFT JOIN ap_open_items ap ON ap.open_item_id = i.open_item_id \
             WHERE i.batch_id = '{batch_id}' ORDER BY i.side DESC, i.ordinal"
        ))
        .await;
    assert_eq!(items.len(), batch.receivables.len() + batch.payables.len());
    let mut open_receivables = Decimal::ZERO;
    let mut open_payables = Decimal::ZERO;
    for item in &items {
        assert_eq!(item["status"], "ISSUED", "{item}");
        assert_eq!(item["lifecycle"], "OPEN", "{item}");
        assert_eq!(item["open_amount"], item["amount"], "{item}");
        assert_eq!(item["original_amount"], item["amount"], "{item}");
        assert_eq!(item["issue_date"], item["document_date"], "{item}");
        assert_eq!(item["item_due_date"], item["due_date"], "{item}");
        assert_eq!(item["accounting_date"], today(), "{item}");
        assert_eq!(item["tax_rows"], 0, "{item}");
        if item["side"] == "RECEIVABLE" {
            open_receivables += dec(item["open_amount"].as_str().unwrap());
        } else {
            open_payables += dec(item["open_amount"].as_str().unwrap());
        }
    }
    assert_eq!(open_receivables, dec(&money(owed)));
    assert_eq!(open_payables, dec(&money(owing)));

    // Each document, journal, number and open item is its own.
    for field in ["header_id", "open_item_id", "journal_id", "document_number"] {
        let distinct: BTreeSet<&str> = items.iter().filter_map(|i| i[field].as_str()).collect();
        assert_eq!(distinct.len(), items.len(), "{field} repeats");
    }
    let tax_lines = world
        .sql(&format!(
            "SELECT 1 AS one FROM book_journal_lines l \
             JOIN opening_batch_items i ON i.journal_id = l.journal_id \
             WHERE i.batch_id = '{batch_id}' AND l.tax_snapshot IS NOT NULL"
        ))
        .await;
    assert!(tax_lines.is_empty(), "an opening document posted tax");
    let journals_posted = world.sql("SELECT id FROM book_journals").await.len();
    assert!(journals_posted >= journals_before + items.len());

    // The same request again is the same receipt and writes nothing.
    let (status, replay) = world
        .submit_keyed("setup.opening.post", &key, payload)
        .await;
    assert!(status.is_success(), "{status} {replay}");
    assert_eq!(replay["receipt"]["result"]["batch_id"], batch_id.as_str());
    assert_eq!(
        world.sql("SELECT id FROM book_journals").await.len(),
        journals_posted
    );
    assert_eq!(world.balances().await, after);
}

/// Property 28: opening items reconcile to their control accounts in the
/// books. For generated batches of 0 to 3 open invoices and 0 to 3 open bills
/// posted to real books, after the post every entered account has moved by
/// exactly its entered balance and no other account has moved, so the
/// receivables and payables control accounts have moved by the totals of the
/// open invoices and bills; each open item is an `OPEN` receivable or payable
/// for its amount with its original date and due date, issued on the opening
/// date; opening documents carry no tax; every document, number, journal and
/// open item of the batch has its own identity; and replaying the command
/// returns the same batch and writes nothing new.
/// Validates: Requirements 5.3, 5.4.
#[test]
fn p28_opening_items_reconcile_to_their_control_accounts() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let Some(world) = runtime.block_on(world("IN", "service")) else {
        return;
    };
    let people = runtime.block_on(people(&world));
    let outcome = runner().run(&batch_strategy(), |batch| {
        runtime.block_on(p28_case(&world, &people, &batch));
        Ok(())
    });
    runtime.block_on(world.finish());
    if let Err(failure) = outcome {
        panic!("{failure}");
    }
}

async fn p16_case(world: &World, people: &People, batch: &Batch) {
    free_the_book(world).await;
    let tag = Uuid::new_v4().simple().to_string()[..8].to_string();
    let balances = world.balances_by_date().await;
    let open_items = world.open_items().await;
    assert_eq!(world.read("setup/opening").await["posted"], Value::Null);

    let posted = world
        .command("setup.opening.post", batch_payload(batch, people, &tag))
        .await;
    let batch_id = posted["batch_id"].as_str().expect("batch id").to_string();
    assert_eq!(
        world.read("setup/opening").await["posted"]["batch_id"],
        batch_id.as_str()
    );

    let reversed = world
        .command(
            "setup.opening.reverse",
            json!({"batch_id": batch_id, "reason": "Entered against the wrong year"}),
        )
        .await;
    assert_eq!(reversed["status"], "REVERSED");
    assert_eq!(
        reversed["documents_voided"],
        batch.receivables.len() + batch.payables.len()
    );

    assert_eq!(
        world.balances_by_date().await,
        balances,
        "a balance differs after the reversal"
    );
    assert_eq!(
        world.open_items().await,
        open_items,
        "an open item differs after the reversal"
    );
    let opening = world.read("setup/opening").await;
    assert_eq!(opening["posted"], Value::Null);
    assert_eq!(opening["batches"][0]["status"], "REVERSED");

    // Reversed once: a second reversal is refused and changes nothing.
    let reason = world
        .refused(
            "setup.opening.reverse",
            json!({"batch_id": batch_id, "reason": "Again"}),
        )
        .await;
    assert_eq!(reason, "opening_already_reversed");
    assert_eq!(world.balances_by_date().await, balances);
}

/// Property 16: reversing a batch leaves the books as they were. For
/// generated batches posted to books that already carry entries and an open
/// invoice of their own, after post then reverse every account's balance on
/// every date, every open receivable and payable, and the batch in force are
/// what they were before the post; the batch is `REVERSED`; a second reversal
/// is refused and changes nothing; and the book is free for the next batch
/// (every case posts one).
/// Validates: Requirements 5.6.
#[test]
fn p16_reversing_a_batch_leaves_the_books_as_they_were() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let Some(world) = runtime.block_on(world("IN", "service")) else {
        return;
    };
    let people = runtime.block_on(async {
        let people = people(&world).await;
        // Books that are not empty: a manual entry and an open invoice.
        world.journal("1200", "3000", "5000.0000").await;
        world.invoice(people.customers[0], "1250.5000").await;
        people
    });
    let outcome = runner().run(&batch_strategy(), |batch| {
        runtime.block_on(p16_case(&world, &people, &batch));
        Ok(())
    });
    runtime.block_on(world.finish());
    if let Err(failure) = outcome {
        panic!("{failure}");
    }
}

#[tokio::test]
async fn an_opening_batch_must_balance_and_reconcile_before_it_posts() {
    let Some(world) = world("IN", "service").await else {
        return;
    };
    let people = people(&world).await;
    let item = |party: Uuid, reference: &str, amount: &str| {
        json!({"party_id": party, "reference": reference, "document_date": days_ago(40).to_string(),
               "due_date": days_ago(10).to_string(), "amount": amount})
    };
    let before = world.balances().await;

    // Out of balance, and the open invoices do not add up to receivables.
    let wrong = json!({
        "as_of_date": today(),
        "lines": [
            {"account_number": "1100", "debit": "700.0000"},
            {"account_number": "1200", "debit": "500.0000"},
            {"account_number": "3000", "credit": "1100.0000"},
        ],
        "receivables": [item(people.customers[0], "INV-7", "450.0000")],
    });
    let preview = world
        .read_post("setup/preview_opening", wrong.clone())
        .await;
    assert_eq!(preview["can_post"], false, "{preview}");
    assert_eq!(
        preview["problems"],
        json!([
            "The trial balance is out by 100.0000: debits are 1200.0000 and credits are \
             1100.0000.",
            "Open invoices add up to 450.0000, but Accounts receivable (1100) is 700.0000 in the \
             trial balance.",
        ])
    );
    let reason = world.refused("setup.opening.post", wrong).await;
    assert!(
        reason.starts_with("opening_has_problems:2:The trial balance is out by 100.0000"),
        "{reason}"
    );
    assert_eq!(
        world.balances().await,
        before,
        "a refused batch posts nothing"
    );
    assert!(world
        .sql("SELECT 1 AS one FROM opening_batches")
        .await
        .is_empty());

    // Sound: an overdue invoice, a bill, cash and capital.
    let sound = json!({
        "as_of_date": today(),
        "lines": [
            {"account_number": "1100", "debit": "700.0000"},
            {"account_number": "1200", "debit": "500.0000"},
            {"account_number": "2000", "credit": "300.0000"},
            {"account_number": "3000", "credit": "900.0000"},
        ],
        "receivables": [
            item(people.customers[0], "INV-7", "450.0000"),
            item(people.customers[1], "INV-9", "250.0000"),
        ],
        "payables": [item(people.suppliers[0], "MP/22", "300.0000")],
    });
    let preview = world
        .read_post("setup/preview_opening", sound.clone())
        .await;
    assert_eq!(preview["can_post"], true, "{preview}");
    assert_eq!(preview["documents"], 3);
    assert_eq!(preview["opening_balance_account"], OPENING);
    assert_eq!(
        preview["journal"],
        json!([
            {"account_number": "1200", "debit": "500.0000", "credit": "0.0000"},
            {"account_number": "3000", "debit": "0.0000", "credit": "900.0000"},
            {"account_number": "3900", "debit": "400.0000", "credit": "0.0000"},
        ])
    );
    let posted = world.command("setup.opening.post", sound.clone()).await;
    let batch_id = posted["batch_id"].as_str().unwrap().to_string();
    let balances = world.balances().await;
    assert_eq!(dec(&balances["1100"]), dec("700"));
    assert_eq!(dec(&balances["1200"]), dec("500"));
    assert_eq!(dec(&balances["2000"]), dec("-300"));
    assert_eq!(dec(&balances["3000"]), dec("-900"));
    assert_eq!(
        dec(balances.get(OPENING).map(String::as_str).unwrap_or("0")),
        Decimal::ZERO,
        "the opening balance account nets to zero"
    );
    let opening = world.read("setup/opening").await;
    assert_eq!(opening["posted"]["items"].as_array().unwrap().len(), 3);
    assert_eq!(opening["posted"]["lines"].as_array().unwrap().len(), 4);
    assert_eq!(opening["posted"]["receivables_total"], "700.0000");

    // One batch a book, and a plain journal reversal does not undo it.
    let reason = world.refused("setup.opening.post", sound).await;
    assert_eq!(reason, format!("opening_already_posted:{batch_id}"));
    let journal_id = posted["journal_id"].as_str().unwrap();
    let reason = world
        .refused("journal.reverse", json!({ "journal_id": journal_id }))
        .await;
    assert_eq!(reason, "journal_not_directly_posted");

    // The customer pays one opening invoice: the batch can no longer be
    // reversed, and the refusal names the invoice.
    let paid = opening["posted"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["reference"] == "INV-7")
        .unwrap()
        .clone();
    world
        .command(
            "payments.receipt.record",
            json!({"source_ref": Uuid::new_v4().to_string(), "amount": "450.0000",
                   "currency": "INR", "party_id": people.customers[0], "book_id": world.book,
                   "funding_account_id": id(&world.sql(
                       "SELECT id FROM chart_of_accounts WHERE account_number = '1200'").await[0]["id"]),
                   "accounting_date": today(), "channel": "MANUAL", "evidence_id": null,
                   "provider_source": null, "beneficiary_id": null,
                   "targets": [{"open_item_id": paid["open_item_id"], "amount": "450.0000"}]}),
        )
        .await;
    let settled = world.balances().await;
    let reason = world
        .refused(
            "setup.opening.reverse",
            json!({"batch_id": batch_id, "reason": "Wrong figures"}),
        )
        .await;
    assert_eq!(reason, "opening_items_in_use:INV-7");
    assert_eq!(world.balances().await, settled);
    assert_eq!(
        world.read("setup/opening").await["posted"]["batch_id"],
        batch_id.as_str()
    );
    world.finish().await;
}

// ---------------------------------------------------------------------------
// S9: setup checklist
// ---------------------------------------------------------------------------

/// The checklist as (key, state, reason).
async fn checklist(world: &World) -> Vec<(String, String, Option<String>)> {
    world.read("setup/checklist").await["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["key"].as_str().unwrap().to_string(),
                i["state"].as_str().unwrap().to_string(),
                i["reason"].as_str().map(str::to_string),
            )
        })
        .collect()
}

fn state_of(items: &[(String, String, Option<String>)], key: &str) -> (String, Option<String>) {
    items
        .iter()
        .find(|i| i.0 == key)
        .map(|i| (i.1.clone(), i.2.clone()))
        .unwrap_or_else(|| panic!("{key} is not on the checklist"))
}

fn done(reason: Option<&str>) -> (String, Option<String>) {
    ("done".to_string(), reason.map(str::to_string))
}

fn open() -> (String, Option<String>) {
    ("open".to_string(), None)
}

#[tokio::test]
async fn the_setup_checklist_follows_the_books() {
    let Some(world) = world("IN", "service").await else {
        return;
    };
    // A new workspace: provisioning gave it its details and its chart.
    let read = world.read("setup/checklist").await;
    let items = checklist(&world).await;
    assert_eq!(
        items.iter().map(|i| i.0.as_str()).collect::<Vec<_>>(),
        vec![
            "company_details",
            "chart_of_accounts",
            "tax_registration",
            "opening_balances",
            "bank_account",
            "first_document"
        ]
    );
    assert_eq!(state_of(&items, "company_details"), done(None));
    assert_eq!(state_of(&items, "chart_of_accounts"), done(None));
    for key in [
        "tax_registration",
        "opening_balances",
        "bank_account",
        "first_document",
    ] {
        assert_eq!(state_of(&items, key), open(), "{key}");
    }
    assert_eq!(read["open_count"], 4);
    assert_eq!(read["complete"], false);
    // The open items are Needs you rows that open their own screen.
    let needs = read["needs_you"].as_array().unwrap();
    assert_eq!(needs.len(), 4);
    assert_eq!(needs[0]["key"], "setup:tax_registration");
    assert_eq!(needs[0]["kind"], "setup");
    assert_eq!(needs[0]["decide"]["kind"], "open_record");
    assert_eq!(needs[0]["open"]["href_kind"], "settings.tax");
    assert!(needs[0]["created_at"].is_string(), "{}", needs[0]);
    assert_eq!(read["items"][3]["open"]["href_kind"], "setup.opening");

    // Opening balances with an open invoice: posted, and the opening invoice
    // is not a first invoice.
    let customer = world.party("Lumen Tea", "CUSTOMER").await;
    let posted = world
        .command(
            "setup.opening.post",
            json!({
                "as_of_date": today(),
                "lines": [
                    {"account_number": "1100", "debit": "400.0000"},
                    {"account_number": "3000", "credit": "400.0000"},
                ],
                "receivables": [{"party_id": customer, "reference": "INV-1",
                                 "document_date": days_ago(20).to_string(),
                                 "due_date": today(), "amount": "400.0000"}],
            }),
        )
        .await;
    let items = checklist(&world).await;
    assert_eq!(state_of(&items, "opening_balances"), done(None));
    assert_eq!(state_of(&items, "first_document"), open());
    let detail = world.read("setup/checklist").await["items"][3]["detail"].clone();
    assert_eq!(detail, format!("Posted as of {}", today()));

    // Reversed: the books hold only what the batch posted and took back, so
    // the step is open again, not skipped.
    world
        .command(
            "setup.opening.reverse",
            json!({"batch_id": posted["batch_id"], "reason": "Wrong year"}),
        )
        .await;
    assert_eq!(
        state_of(&checklist(&world).await, "opening_balances"),
        open()
    );

    // The books get entries of their own: opening balances were skipped.
    world.journal("1200", "3000", "1000.0000").await;
    assert_eq!(
        state_of(&checklist(&world).await, "opening_balances"),
        done(Some("skipped"))
    );

    // A person says two steps do not apply to this company; one cannot be
    // waived at all.
    let before = world.read("setup/checklist").await;
    world
        .command(
            "setup.checklist.choose",
            json!({"not_needed": ["tax_registration", "bank_account"]}),
        )
        .await;
    let items = checklist(&world).await;
    assert_eq!(
        state_of(&items, "tax_registration"),
        done(Some("not_needed"))
    );
    assert_eq!(state_of(&items, "bank_account"), done(Some("not_needed")));
    let reason = world
        .refused(
            "setup.checklist.choose",
            json!({"not_needed": ["first_document"]}),
        )
        .await;
    assert_eq!(reason, "step_cannot_be_skipped:first_document");
    // Choosing again with an empty list makes them needed again.
    world
        .command("setup.checklist.choose", json!({"not_needed": []}))
        .await;
    assert_eq!(world.read("setup/checklist").await, before);

    // The records themselves complete the rest. The invoice comes first: the
    // registration below is only a row, with no pack behind it to work out tax.
    world.invoice(customer, "250.0000").await;
    world
        .exec(
            "INSERT INTO tenant_tax_registrations (pack_id, pack_version, jurisdiction) \
             VALUES ('in-gst', '2026.1.0', 'IN-MH')",
        )
        .await;
    world
        .command(
            "banking.account.open",
            json!({"account_key": "current", "display_name": "Current account",
                   "institution": "Sample Bank", "currency": "INR",
                   "external_ref_masked": "****0000", "connector": "CSV",
                   "posting_role": "LEDGER",
                   "ledger_account_id": world.account_id("1200").await}),
        )
        .await;
    let read = world.read("setup/checklist").await;
    let items = checklist(&world).await;
    assert_eq!(state_of(&items, "tax_registration"), done(None));
    assert_eq!(state_of(&items, "bank_account"), done(None));
    assert_eq!(state_of(&items, "first_document"), done(None));
    assert_eq!(read["complete"], true, "{read}");
    assert_eq!(read["needs_you"], json!([]));

    // Nothing was stored about the list itself: the only table is the choice.
    let choices = world
        .sql("SELECT step, not_needed, source FROM setup_choices ORDER BY step")
        .await;
    assert_eq!(choices.len(), 3);
    assert!(choices
        .iter()
        .all(|c| c["not_needed"] == false && c["source"] == "PERSON"));
    world.finish().await;
}

// ---------------------------------------------------------------------------
// S9: firm templates
// ---------------------------------------------------------------------------

const ISSUER: &str = "https://issuer.test";

fn template_account(code: &str, name: &str, kind: &str, parent: Option<&str>) -> TemplateAccount {
    TemplateAccount {
        code: code.into(),
        name: name.into(),
        kind: kind.into(),
        parent: parent.map(str::to_string),
    }
}

fn trading_template(name: &str) -> TemplateInput {
    TemplateInput {
        name: name.into(),
        description: "Small trading companies".into(),
        accounts: vec![
            template_account("1000", "Cash in hand", "Asset", None),
            template_account("1200", "Bank accounts", "Asset", None),
            template_account("1210", "Current account", "Asset", Some("1200")),
            template_account("3000", "Capital", "Equity", None),
            template_account("6400", "Bank charges and fees", "Expense", None),
            template_account("6990", "Sundry expenses", "Expenses", None),
        ],
        not_needed: vec!["bank_account".into()],
    }
}

fn uuid_of(value: &Value) -> Uuid {
    value["id"].as_str().expect("id").parse().expect("uuid")
}

#[tokio::test]
async fn a_firm_saves_a_template_and_applies_it_to_a_client() {
    let Some(mut world) = world("IN", "service").await else {
        return;
    };
    let reg = world.registry.clone();
    let reg = reg.as_ref();
    let (owner, tenant) = (world.owner, world.tenant);
    let owner_token = world.token.clone();

    // A firm with a partner and one member of staff; the workspace's owner
    // attaches it, and the partner puts the member of staff on the client.
    let partner = world.person().await;
    let staff = world.person().await;
    let stranger = world.person().await;
    let firm = uuid_of(
        &firms::create_firm(reg, partner, ISSUER, "Birch & Co")
            .await
            .expect("firm"),
    );
    let link = firms::create_link(
        reg,
        firm,
        partner,
        LinkKind::Member { firm_role: "STAFF" },
        Some("Asha".into()),
        None,
    )
    .await
    .expect("member link");
    firms::join_firm(reg, staff, ISSUER, &link.token)
        .await
        .expect("join");
    let link = firms::create_link(reg, firm, partner, LinkKind::Client, None, None)
        .await
        .expect("client link");
    firms::attach_with_link(reg, owner, tenant, &link.token, "FINANCE_MANAGER")
        .await
        .expect("attach");

    // Saving: a partner may, staff may not, an outsider learns nothing.
    assert!(matches!(
        firm_templates::create(reg, firm, staff, trading_template("Trading")).await,
        Err(TemplateError::Forbidden)
    ));
    assert!(matches!(
        firm_templates::create(reg, firm, stranger, trading_template("Trading")).await,
        Err(TemplateError::NotFound)
    ));
    assert!(matches!(
        firm_templates::list(reg, firm, stranger).await,
        Err(TemplateError::NotFound)
    ));
    let mut looped = trading_template("Looped");
    looped.accounts[1].parent = Some("1210".into());
    match firm_templates::create(reg, firm, partner, looped).await {
        Err(TemplateError::Invalid(why)) => assert_eq!(
            why,
            "Account 2 of the chart: Its parents form a loop: 1200 → 1210 → 1200."
        ),
        other => panic!("a looped chart was saved: {other:?}"),
    }
    let saved = firm_templates::create(reg, firm, partner, trading_template("Trading"))
        .await
        .expect("template");
    let template = uuid_of(&saved);
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["accounts"][5]["type"], "EXPENSE", "{saved}");
    assert!(matches!(
        firm_templates::create(reg, firm, partner, trading_template(" trading ")).await,
        Err(TemplateError::Conflict(_))
    ));
    let listed = firm_templates::list(reg, firm, staff).await.expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["account_count"], 6);
    assert_eq!(listed[0]["not_needed"], json!(["bank_account"]));

    // Replacing needs the version that was read.
    let mut revised = trading_template("Trading");
    revised
        .accounts
        .push(template_account("6991", "Staff welfare", "Expense", None));
    assert!(matches!(
        firm_templates::update(reg, firm, partner, template, 7, revised.clone()).await,
        Err(TemplateError::Conflict(_))
    ));
    let updated = firm_templates::update(reg, firm, partner, template, 1, revised)
        .await
        .expect("update");
    assert_eq!(updated["version"], 2);

    // The client's books already use account 1000.
    world.journal("1000", "3000", "750.0000").await;
    let before = world.chart().await;

    // The owner is not in the firm, the partner is not on the client's books,
    // and staff are not on this client yet: none of them can apply it.
    let payload = json!({"firm_id": firm, "template_id": template});
    assert_eq!(
        world.refused("setup.template.apply", payload.clone()).await,
        "template_not_available"
    );
    let manager_scopes = core_lib::workspaces::members::default_scopes("FINANCE_MANAGER");
    world.token = token_with(staff, tenant, &manager_scopes);
    let (status, _) = world.submit("setup.template.apply", payload.clone()).await;
    assert!(!status.is_success(), "staff with no assignment got in");
    assert_eq!(world.chart().await, before);

    // Assigned, the member of staff applies it under their own role.
    firms::assign(reg, partner, firm, tenant, staff, "FINANCE_MANAGER")
        .await
        .expect("assign");
    world.token = token_with(staff, tenant, &manager_scopes);
    let result = world.command("setup.template.apply", payload.clone()).await;
    assert_eq!(result["template"]["version"], 2, "{result}");
    assert_eq!(result["created"], json!(["1210", "6990", "6991"]));
    assert_eq!(result["updated"], json!(["1200", "6400"]));
    assert_eq!(result["not_needed"], json!(["bank_account"]));
    // 1000 has entries and 3000 too: both are kept, and the result says so.
    assert_eq!(result["kept"], 2);
    assert_eq!(
        result["kept_rows"][0]["messages"][0],
        "Account 1000 is already in your chart as \"Cash\" (Asset). It has entries, so it is \
         left as it is."
    );
    assert_eq!(world.account("1000").await["account_name"], "Cash");
    assert_eq!(world.account("3000").await["account_name"], "Owner equity");
    assert_eq!(world.account("1200").await["account_name"], "Bank accounts");
    assert_eq!(world.account("1210").await["parent"], "1200");
    assert_eq!(
        world.account("6400").await["account_name"],
        "Bank charges and fees"
    );
    assert_eq!(world.account("6990").await["account_type"], "EXPENSE");

    // The template's choice is the workspace's, and the checklist follows it.
    let choices = world
        .sql("SELECT step, not_needed, source, template_id::text AS template_id FROM setup_choices ORDER BY step")
        .await;
    assert_eq!(choices.len(), 3);
    assert!(choices.iter().all(|c| c["source"] == "TEMPLATE"
        && c["template_id"] == template.to_string().as_str()
        && c["not_needed"] == (c["step"] == "bank_account")));
    let items = checklist(&world).await;
    assert_eq!(state_of(&items, "bank_account"), done(Some("not_needed")));
    assert_eq!(state_of(&items, "tax_registration"), open());

    // Applying it again writes nothing new.
    let after = world.chart().await;
    let again = world.command("setup.template.apply", payload.clone()).await;
    assert_eq!(again["created"], json!([]));
    assert_eq!(again["updated"], json!([]));
    assert_eq!(world.chart().await, after);

    // A client that is set up becomes the pattern for the next one.
    let exported = world.read("setup/chart_template").await;
    assert_eq!(exported["not_needed"], json!(["bank_account"]));
    let accounts: Vec<TemplateAccount> =
        serde_json::from_value(exported["accounts"].clone()).expect("template accounts");
    assert_eq!(accounts.len(), after.len());
    assert!(accounts
        .iter()
        .any(|a| a.code == "1210" && a.parent.as_deref() == Some("1200")));
    let copied = firm_templates::create(
        reg,
        firm,
        partner,
        TemplateInput {
            name: "From this client".into(),
            description: String::new(),
            accounts,
            not_needed: vec!["bank_account".into()],
        },
    )
    .await
    .expect("a client's chart is a valid template");
    assert_eq!(copied["accounts"].as_array().unwrap().len(), after.len());

    // Archived: kept, and no longer applicable.
    firm_templates::archive(reg, firm, partner, template)
        .await
        .expect("archive");
    assert_eq!(
        world.refused("setup.template.apply", payload).await,
        "template_not_available"
    );
    assert_eq!(
        firm_templates::list(reg, firm, staff).await.unwrap().len(),
        1
    );
    assert_eq!(
        firm_templates::get(reg, firm, staff, template)
            .await
            .unwrap()["status"],
        "ARCHIVED"
    );
    let events = world_events(&world, template).await;
    assert_eq!(events, vec!["CREATED", "UPDATED", "ARCHIVED"]);

    // Every apply is a receipt in the client's own books.
    world.token = owner_token;
    let receipts = world
        .sql(
            "SELECT 1 AS one FROM command_receipts \
             WHERE operation = 'setup.template.apply' AND state = 'SUCCEEDED'",
        )
        .await;
    assert_eq!(receipts.len(), 2);
    world.finish().await;
}

async fn world_events(world: &World, template: Uuid) -> Vec<String> {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    world
        .registry
        .catalog
        .query_all(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(
                "SELECT action FROM global_catalog.firm_template_events \
                 WHERE template_id = '{template}' ORDER BY id"
            ),
        ))
        .await
        .expect("events")
        .iter()
        .map(|r| r.try_get::<String>("", "action").unwrap())
        .collect()
}
