//! Bringing a client's books in, through the mounted routes and the worker's own
//! steps (spec `.kiro/specs/client-migration`): files are read, confirmed,
//! reviewed, posted as one batch, undone exactly, and never doubled.
//!
//! Runs against any reachable Postgres, like `onboarding_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=127.0.0.1 LEDGERMIND_TEST_PG_PORT=55461 \
//! LEDGERMIND_TEST_PG_USER=postgres LEDGERMIND_TEST_PG_PASSWORD=postgres \
//! cargo test --test client_import_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

#[path = "support/onboarding_world.rs"]
mod world;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use core_lib::finance::authorization::{resolve_rest, RequestSelection, ResolvedExecutionContext};
use core_lib::finance::client_import::work;
use core_lib::media::MediaBackend;
use core_lib::workspaces::{schema_name, OWNER_SCOPES};
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use rust_decimal::Decimal;
use serde_json::{json, Value};
use uuid::Uuid;
use world::{today, token_with, world, World};

const ROOT: &str = "/api/v2/finance/imports";

struct Client {
    world: World,
    ctx: ResolvedExecutionContext,
    media: Arc<MediaBackend>,
    folder: PathBuf,
}

/// The program whose isolated mode reads files: this test's own has none.
fn reader() -> Option<&'static Path> {
    Some(Path::new(env!("CARGO_BIN_EXE_core")))
}

impl Client {
    async fn start() -> Option<Client> {
        // The routes ask only whether there is a file store.
        let folder = std::env::temp_dir().join(format!("lm-import-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        std::env::set_var("MEDIA_STORAGE_BACKEND", "local");
        std::env::set_var("MEDIA_STORAGE_ROOT", std::env::temp_dir());
        let world = world("IN", "service").await?;
        let auth = core_lib::auth::TenantContext {
            user_id: world.owner.to_string(),
            tenant_id: world.tenant.to_string(),
            schema_name: schema_name(world.tenant),
            scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
        };
        let selection = RequestSelection {
            book_id: Some(world.book),
            ..RequestSelection::default()
        };
        let ctx = resolve_rest(&world.registry, &auth, &selection)
            .await
            .expect("owner");
        Some(Client {
            media: Arc::new(MediaBackend::Local {
                root: folder.clone(),
            }),
            world,
            ctx,
            folder,
        })
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let payload = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let request = self
            .world
            .headers(
                Request::builder()
                    .method(method)
                    .uri(format!("{ROOT}{path}")),
            )
            .header("content-type", "application/json")
            .body(payload)
            .unwrap();
        let (status, body) = self.world.request(request).await;
        (status.as_u16(), body)
    }

    async fn ok(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, answer) = self.call(method, path, body).await;
        assert!(
            (200..300).contains(&status),
            "{method} {path}: {status} {answer}"
        );
        answer["data"].clone()
    }

    async fn new_import(&self, source: &str) -> String {
        let made = self
            .ok("POST", "", json!({"source": source, "as_of_date": today()}))
            .await;
        format!("/{}", made["id"].as_str().unwrap())
    }

    /// Store a file as an upload does, and add it to the import.
    async fn add(&self, import: &str, role: &str, text: &str) -> Value {
        let media = Uuid::new_v4();
        let key = format!("uploads/{media}");
        self.media
            .put(&key, "text/plain", text.as_bytes())
            .await
            .unwrap();
        self.world
            .exec(&format!(
                "INSERT INTO media_objects (id, bucket, object_key, content_type, size_bytes, \
                                            checksum_sha256, original_filename) \
                 VALUES ('{media}', 'media', '{key}', 'text/plain', {}, '{}', '{role}.csv')",
                text.len(),
                core_lib::media::sha256_hex(text.as_bytes())
            ))
            .await;
        self.ok(
            "POST",
            &format!("{import}/files"),
            json!({"media_id": media, "role": role}),
        )
        .await
    }

    /// Let the worker do everything that waits.
    async fn work(&self) {
        let mut steps = 0;
        while work::step(&self.world.registry, &self.ctx, &self.media, reader())
            .await
            .expect("a step")
        {
            steps += 1;
            assert!(steps < 100, "it ends");
        }
    }

    /// Confirm every file as it was suggested.
    async fn confirm(&self, import: &str) {
        self.work().await;
        let seen = self.ok("GET", import, Value::Null).await;
        for file in seen["files"].as_array().unwrap() {
            assert_eq!(file["state"], "read", "{file}");
            self.ok(
                "POST",
                &format!("{import}/files/{}", file["id"].as_str().unwrap()),
                json!({"confirmed": true, "settings": {"columns": file["layout"]["suggested"]}}),
            )
            .await;
        }
        self.work().await;
    }

    /// Every balance that is not zero: an undone import leaves its journals and
    /// their reversals, which come to nothing.
    async fn balances(&self) -> std::collections::BTreeMap<String, String> {
        let mut held = self.world.balances().await;
        held.retain(|_, net| !net.parse::<Decimal>().expect("money").is_zero());
        held
    }

    async fn review(&self, import: &str) -> Value {
        self.ok("GET", &format!("{import}/review"), Value::Null)
            .await
    }

    async fn post(&self, import: &str) -> Value {
        let review = self.review(import).await;
        assert_eq!(review["can_post"], true, "{review}");
        self.ok(
            "POST",
            &format!("{import}/post"),
            json!({"digest": review["digest"]}),
        )
        .await;
        self.work().await;
        self.ok("GET", import, Value::Null).await
    }

    async fn undo(&self, import: &str) -> Value {
        self.ok(
            "POST",
            &format!("{import}/reverse"),
            json!({"reason": "Wrong date"}),
        )
        .await;
        self.work().await;
        self.ok("GET", import, Value::Null).await
    }

    /// Rows that must never grow when the same thing is done twice.
    async fn counts(&self) -> Value {
        self.world
            .sql(
                "SELECT (SELECT count(*) FROM chart_of_accounts) AS accounts, \
                        (SELECT count(*) FROM parties) AS contacts, \
                        (SELECT count(*) FROM opening_batches WHERE status = 'POSTED') AS batches, \
                        (SELECT count(*) FROM ar_open_items WHERE lifecycle = 'OPEN') AS receivables, \
                        (SELECT count(*) FROM ap_open_items WHERE lifecycle = 'OPEN') AS payables",
            )
            .await[0]
            .clone()
    }

    async fn finish(self) {
        let _ = std::fs::remove_dir_all(&self.folder);
        self.world.finish().await;
    }
}

const MASTERS: &str = r#"<ENVELOPE><BODY><IMPORTDATA><REQUESTDATA><TALLYMESSAGE>
<GROUP NAME="North Zone Debtors"><PARENT>Sundry Debtors</PARENT></GROUP>
<LEDGER NAME="Cash"><PARENT>Cash-in-hand</PARENT><OPENINGBALANCE>-13500.25</OPENINGBALANCE></LEDGER>
<LEDGER NAME="Rent paid"><PARENT>Indirect Expenses</PARENT><OPENINGBALANCE>-1200.00</OPENINGBALANCE></LEDGER>
<LEDGER NAME="Proprietor"><PARENT>Capital Account</PARENT><OPENINGBALANCE>13200.25</OPENINGBALANCE></LEDGER>
<LEDGER NAME="Asha &amp; Sons"><PARENT>North Zone Debtors</PARENT><OPENINGBALANCE>-3000.00</OPENINGBALANCE>
 <PARTYGSTIN>27AAPFU0939F1ZV</PARTYGSTIN>
 <BILLALLOCATIONS.LIST><NAME>INV-1</NAME><BILLDATE>20260110</BILLDATE><OPENINGBALANCE>-2000.00</OPENINGBALANCE></BILLALLOCATIONS.LIST>
</LEDGER>
<LEDGER NAME="Binod Stores"><PARENT>Sundry Debtors</PARENT><OPENINGBALANCE>500.00</OPENINGBALANCE></LEDGER>
<LEDGER NAME="Charu Paper"><PARENT>Sundry Creditors</PARENT><OPENINGBALANCE>4000.00</OPENINGBALANCE>
 <BILLALLOCATIONS.LIST><NAME>B-77</NAME><BILLDATE>20260201</BILLDATE><OPENINGBALANCE>4000.00</OPENINGBALANCE></BILLALLOCATIONS.LIST>
</LEDGER>
</TALLYMESSAGE></REQUESTDATA></IMPORTDATA></BODY></ENVELOPE>"#;

#[tokio::test]
async fn a_tally_client_comes_over_and_goes_back() {
    let Some(client) = Client::start().await else {
        return;
    };
    let (balances, by_date) = (
        client.balances().await,
        client.world.balances_by_date().await,
    );
    let import = client.new_import("tally").await;
    client.add(&import, "masters", MASTERS).await;
    let before = client.review(&import).await;
    assert!(before["problems"][0]
        .as_str()
        .unwrap()
        .contains("still being read"));
    client.work().await;
    let unconfirmed = client.review(&import).await;
    assert_eq!(unconfirmed["can_post"], false);
    assert!(unconfirmed["problems"][0]
        .as_str()
        .unwrap()
        .contains("confirm it"));

    client.confirm(&import).await;
    let review = client.review(&import).await;
    assert_eq!(review["totals"]["difference"], "0.0000", "{review}");
    assert_eq!(
        (&review["open_invoices"], &review["open_bills"]),
        (&json!(2), &json!(1))
    );
    assert_eq!(review["advances"][0]["contact"], "Binod Stores");
    assert_eq!(client.balances().await, balances, "a review writes nothing");

    // An old digest posts nothing.
    let (status, _) = client
        .call(
            "POST",
            &format!("{import}/post"),
            json!({"digest": "0".repeat(64)}),
        )
        .await;
    assert_eq!(status, 409);
    let posted = client.post(&import).await;
    assert_eq!(posted["state"], "posted", "{posted}");
    let held = client.balances().await;
    let on = |number: &str| held.get(number).map(String::as_str);
    assert_eq!(on("1000"), Some("13500.2500"));
    assert_eq!(on("1100"), Some("3000.0000"));
    assert_eq!(on("2000"), Some("-4000.0000"));
    assert_eq!(on("3900"), None, "the opening balance account nets to zero");
    assert_eq!(client.world.open_items().await.len(), 3);

    // The same files again: nothing new, and not a second batch.
    let after = client.counts().await;
    let again = client.new_import("tally").await;
    client.add(&again, "masters", MASTERS).await;
    client.confirm(&again).await;
    let second = client.review(&again).await;
    assert_eq!(
        (&second["accounts"]["new"], &second["contacts"]["new"]),
        (&json!(0), &json!(0))
    );
    assert!(second["problems"][0]
        .as_str()
        .unwrap()
        .contains("already posted"));
    let (status, _) = client
        .call(
            "POST",
            &format!("{again}/post"),
            json!({"digest": second["digest"]}),
        )
        .await;
    assert_eq!(status, 409);
    assert_eq!(client.counts().await, after);

    // Undone, every balance on every date is what it was.
    let undone = client.undo(&import).await;
    assert_eq!(undone["state"], "reversed", "{undone}");
    assert_eq!(client.balances().await, balances);
    assert_eq!(client.world.balances_by_date().await, by_date);
    assert!(client.world.open_items().await.is_empty());

    // Posted once more, it uses the accounts and contacts that are there.
    assert_eq!(client.post(&again).await["state"], "posted");
    assert_eq!(client.counts().await, after);
    assert_eq!(client.balances().await, held);
    client.finish().await;
}

#[tokio::test]
async fn a_file_that_stops_its_reader_is_given_up() {
    let Some(client) = Client::start().await else {
        return;
    };
    let import = client.new_import("zoho").await;
    client
        .add(
            &import,
            "accounts",
            "Account Name,Account Type\nTill,Cash\n",
        )
        .await;
    let stops = Some(Path::new("/usr/bin/false"));
    let mut tries = 0;
    while work::step(&client.world.registry, &client.ctx, &client.media, stops)
        .await
        .expect("a step")
    {
        tries += 1;
        assert!(tries < 10, "it is tried for ever");
    }
    assert_eq!(tries, 3);
    let file = client.ok("GET", &import, Value::Null).await["files"][0].clone();
    assert_eq!(file["state"], "failed", "{file}");
    assert!(file["problems"][0].as_str().unwrap().contains("3 tries"));

    // Asked for again, it is read again.
    let at = format!("{import}/files/{}", file["id"].as_str().unwrap());
    client
        .ok("POST", &at, json!({"settings": {}, "confirmed": false}))
        .await;
    client.work().await;
    let file = client.ok("GET", &import, Value::Null).await["files"][0].clone();
    assert_eq!((&file["state"], &file["rows"]), (&json!("read"), &json!(1)));
    client.finish().await;
}

#[tokio::test]
async fn tables_are_mapped_by_a_person_and_a_failure_is_explained() {
    let Some(mut client) = Client::start().await else {
        return;
    };
    let import = client.new_import("quickbooks").await;
    client
        .add(
            &import,
            "accounts",
            "Full name,Type\nPetty cash,Bank\nSales,Income\nThings,Curios\n",
        )
        .await;
    client
        .add(&import, "trial_balance", "Trial Balance\n\n,What,In,Out\n,Petty cash,\"1,500.00\",\n,Sales,,\"1,000.00\"\n,Things,,500.00\n,TOTAL,\"1,500.00\",\"1,500.00\"\n")
        .await;
    // The same file again is the same file.
    let twice = client
        .add(
            &import,
            "accounts",
            "Full name,Type\nPetty cash,Bank\nSales,Income\nThings,Curios\n",
        )
        .await;
    assert_eq!(twice["files"].as_array().unwrap().len(), 2);
    client.work().await;
    let seen = client.ok("GET", &import, Value::Null).await;
    let file = |role: &str| {
        seen["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["role"] == role)
            .unwrap()
            .clone()
    };
    let balance = file("trial_balance");
    assert_eq!(
        balance["layout"]["suggested"],
        json!({}),
        "nothing is guessed"
    );
    let set = |file: &Value| format!("{import}/files/{}", file["id"].as_str().unwrap());
    let (status, body) = client
        .call(
            "POST",
            &set(&balance),
            json!({"confirmed": true, "settings": {"columns": {"name": 1}}}),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    client
        .ok("POST", &set(&balance), json!({"confirmed": true, "settings": {"columns": {"name": 1, "debit": 2, "credit": 3}}}))
        .await;
    let accounts = file("accounts");
    client
        .ok(
            "POST",
            &set(&accounts),
            json!({"confirmed": true, "settings": {"columns": accounts["layout"]["suggested"]}}),
        )
        .await;
    client.work().await;
    let review = client.review(&import).await;
    let problems = review["problems"].to_string();
    assert!(
        problems.contains("Things: choose an account for it"),
        "{problems}"
    );
    let review = client
        .ok(
            "POST",
            &format!("{import}/choices"),
            json!({"accounts": {"things": {"action": "create", "kind": "EQUITY"}}}),
        )
        .await;
    assert_eq!(review["can_post"], true, "{review}");
    let listed = client
        .ok(
            "GET",
            &format!("{import}/review/accounts?new=true"),
            Value::Null,
        )
        .await;
    // Petty cash is in the starter chart already, so it is used, not created.
    assert_eq!(listed["total"], 2);

    // Approved, and then the person loses the access it takes.
    client
        .ok(
            "POST",
            &format!("{import}/post"),
            json!({"digest": review["digest"]}),
        )
        .await;
    let (status, _) = client
        .call("POST", &format!("{import}/discard"), Value::Null)
        .await;
    assert_eq!(status, 409, "it is being posted");
    client
        .world
        .exec("UPDATE global_catalog.entity_memberships SET granted_scopes = ARRAY['ledger:read']")
        .await;
    let before = client.counts().await;
    client.work().await;
    let state = client
        .world
        .sql("SELECT state, problem FROM client_imports")
        .await;
    assert_eq!(state[0]["state"], "OPEN");
    assert!(
        state[0]["problem"]
            .as_str()
            .unwrap()
            .contains("no longer have the access"),
        "{state:?}"
    );
    assert_eq!(client.counts().await, before, "nothing was posted");

    // Somebody who only reads gets nowhere.
    client.world.token = token_with(
        client.world.owner,
        client.world.tenant,
        &["ledger:read".to_string()],
    );
    assert_eq!(client.call("GET", "", Value::Null).await.0, 403);
    client.finish().await;
}

#[tokio::test]
async fn an_import_is_not_undone_under_a_payment() {
    let Some(client) = Client::start().await else {
        return;
    };
    let import = client.new_import("tally").await;
    client.add(&import, "masters", MASTERS).await;
    client.confirm(&import).await;
    client.post(&import).await;
    let paid = client
        .world
        .sql(
            "SELECT i.open_item_id, i.party_id, \
                    (SELECT id FROM chart_of_accounts WHERE account_number = '1200') AS bank \
             FROM opening_batch_items i WHERE i.reference = 'INV-1'",
        )
        .await[0]
        .clone();
    client
        .world
        .command(
            "payments.receipt.record",
            json!({"source_ref": Uuid::new_v4().to_string(), "amount": "2000.0000",
                   "currency": "INR", "party_id": paid["party_id"], "book_id": client.world.book,
                   "funding_account_id": paid["bank"], "accounting_date": today(),
                   "channel": "MANUAL", "evidence_id": null, "provider_source": null,
                   "beneficiary_id": null,
                   "targets": [{"open_item_id": paid["open_item_id"], "amount": "2000.0000"}]}),
        )
        .await;
    let kept = client.undo(&import).await;
    assert_eq!(kept["state"], "posted");
    assert!(
        kept["problem"].as_str().unwrap().contains("INV-1"),
        "{kept}"
    );
    client.finish().await;
}

/// Property 3: reversing a posted import restores every balance on every date
/// and leaves no open item, whatever was in it; and posting the same files again
/// creates no account and no contact.
/// Validates: Requirements 4.1, 4.3
#[tokio::test(flavor = "multi_thread")]
async fn property_3_undoing_restores_the_books() {
    let Some(client) = Client::start().await else {
        return;
    };
    client.world.journal("1000", "3000", "42.0000").await;
    let (balances, by_date) = (
        client.balances().await,
        client.world.balances_by_date().await,
    );
    let handle = tokio::runtime::Handle::current();
    let strategy = (
        prop::collection::btree_map("[A-Z][a-z]{3,8}", 1_i64..10_i64.pow(9), 1..4),
        prop::collection::vec((any::<bool>(), 0_u8..3, 1_i64..10_i64.pow(8)), 0..4),
    );
    // Each case posts and undoes real documents, so the count is what a CI
    // database does in a couple of minutes.
    let mut runner = TestRunner::new(Config {
        cases: 100,
        failure_persistence: None,
        ..Config::default()
    });
    runner
        .run(&strategy, |(accounts, items)| {
            tokio::task::block_in_place(|| {
                handle.block_on(async {
                    let money = |units: i64| Decimal::new(units, 4).to_string();
                    let (mut chart, mut lines) = (String::from("Name,Type\n"), String::from("Name,Debit,Credit\n"));
                    let mut total = 0;
                    for (name, units) in &accounts {
                        chart.push_str(&format!("{name},Expense\n"));
                        lines.push_str(&format!("{name},{},\n", money(*units)));
                        total += units;
                    }
                    let (mut invoices, mut bills) = (String::from("Customer,Num,Date,Balance\n"), String::from("Vendor,Num,Date,Balance\n"));
                    let (mut owed, mut owing) = (0, 0);
                    for (n, (sale, party, units)) in items.iter().enumerate() {
                        let row = format!("Contact {party},N-{n},2026-01-05,{}\n", money(*units));
                        if *sale { invoices.push_str(&row); owed += units } else { bills.push_str(&row); owing += units }
                    }
                    chart.push_str("A/R,Accounts receivable (A/R)\nA/P,Accounts payable (A/P)\nCapital,Equity\n");
                    if owed > 0 { lines.push_str(&format!("A/R,{},\n", money(owed))); }
                    if owing > 0 { lines.push_str(&format!("A/P,,{}\n", money(owing))); }
                    let rest = total + owed - owing;
                    if rest != 0 {
                        let (debit, credit) = if rest > 0 { (String::new(), money(rest)) } else { (money(-rest), String::new()) };
                        lines.push_str(&format!("Capital,{debit},{credit}\n"));
                    }
                    let import = client.new_import("other").await;
                    client.add(&import, "accounts", &chart).await;
                    client.add(&import, "trial_balance", &lines).await;
                    if owed > 0 { client.add(&import, "open_invoices", &invoices).await; }
                    if owing > 0 { client.add(&import, "open_bills", &bills).await; }
                    client.confirm(&import).await;
                    prop_assert_eq!(&client.post(&import).await["state"], "posted");
                    let after = client.counts().await;
                    prop_assert_eq!(&client.undo(&import).await["state"], "reversed");
                    prop_assert_eq!(client.balances().await, balances.clone());
                    prop_assert_eq!(client.world.balances_by_date().await, by_date.clone());
                    prop_assert!(client.world.open_items().await.is_empty());
                    let again = client.review(&import).await;
                    prop_assert_eq!(&again["accounts"]["new"], &json!(0));
                    prop_assert_eq!(&again["contacts"]["new"], &json!(0));
                    let now = client.counts().await;
                    prop_assert_eq!((&now["accounts"], &now["contacts"]), (&after["accounts"], &after["contacts"]));
                    Ok(())
                })
            })
        })
        .unwrap();
    client.finish().await;
}
