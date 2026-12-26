//! Database-backed proofs for payment runs (spec `.kiro/specs/payment-runs/`):
//! the whole life of a run from approved intents to a statement line that
//! confirms each payment, properties 1, 2 and 5, and the refusals.
//!
//! Runs against ANY reachable Postgres, like `workspace_defaults_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test payment_runs_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::{Days, NaiveDate};
use core_lib::config::{DbTarget, Settings};
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{
    resolve_mcp, resolve_worker, RequestSelection, ResolvedExecutionContext,
};
use core_lib::finance::banking::xml;
use core_lib::finance::identity::{self, OrganizationTarget, ProvisionCompanyRequest};
use core_lib::finance::payment_runs;
use core_lib::workspaces::{schema_name, Preferences, OWNER_SCOPES};
use http_body_util::BodyExt;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use rust_decimal::Decimal;
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
use serde_json::{json, Value};
use tokio::sync::RwLock;
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "payment-runs-test-secret";
const CASES: u32 = 100;
/// The vault key is process-wide; the one test that takes it away holds this
/// for writing, every other test for reading.
static VAULT: RwLock<()> = RwLock::const_new(());
const VAULT_ENV: &str = "FINANCE_SECRETS_KEY";
const OUR_ACCOUNT: &str = "001122334455667";
const OUR_IFSC: &str = "ICIC0000001";
const VENDOR_IFSC: &str = "HDFC0001234";

fn set_vault_key() {
    std::env::set_var(VAULT_ENV, STANDARD.encode([7u8; 32]));
}

struct World {
    admin: DatabaseConnection,
    name: String,
    registry: Arc<DbRegistry>,
    router: axum::Router,
    seq: AtomicU32,
    tenant: Uuid,
    entity: Uuid,
    book: Uuid,
    owner: Uuid,
    token: String,
    /// The ledger account of `bank`, and an expense account.
    funding: Uuid,
    fees: Uuid,
    bank: Uuid,
    import: Uuid,
    vendors: Vec<Vendor>,
}

struct Vendor {
    party: Uuid,
    payee: Uuid,
    account: String,
}

fn token(user: Uuid, tenant: Uuid) -> String {
    let now = chrono::Utc::now().timestamp();
    let claims = json!({
        "sub": user.to_string(), "iat": now, "exp": now + 7200,
        "active_tenant_context": tenant.to_string(),
        "tenant_mappings": [{
            "tenant_id": tenant.to_string(), "schema_name": schema_name(tenant),
            "scopes": OWNER_SCOPES,
        }],
    });
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .expect("token")
}

fn id(value: &Value) -> Uuid {
    Uuid::parse_str(value.as_str().unwrap_or_else(|| panic!("id, got {value}"))).expect("uuid")
}

fn money(cents: i64) -> String {
    core_lib::render::format_money(&Decimal::new(cents, 2))
}

async fn world() -> Option<World> {
    let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
        eprintln!("payment_runs_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
        return None;
    };
    // Every test writes the same value, so a concurrent set cannot differ.
    std::env::set_var("JWT_SIGNING_SECRET", SECRET);
    set_vault_key();
    let port: u16 = std::env::var("LEDGERMIND_TEST_PG_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(5432);
    let user = std::env::var("LEDGERMIND_TEST_PG_USER").unwrap_or_else(|_| "postgres".into());
    let password = std::env::var("LEDGERMIND_TEST_PG_PASSWORD").unwrap_or_default();
    let target = |db: &str| DbTarget::new(&host, port, db, &user, &password);
    let admin = Database::connect(target("postgres").url())
        .await
        .expect("admin database");
    let name = format!("lm_pr_{}", &Uuid::new_v4().simple().to_string()[..12]);
    admin
        .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
        .await
        .expect("scratch database");
    let registry = Arc::new(
        DbRegistry::from_settings(&Settings {
            global_catalog: target(&name),
            tenant_pool: target(&name),
        })
        .await
        .expect("registry"),
    );
    registry
        .catalog
        .execute_unprepared(
            "CREATE EXTENSION IF NOT EXISTS \"uuid-ossp\" WITH SCHEMA public; \
             CREATE SCHEMA IF NOT EXISTS global_catalog;",
        )
        .await
        .expect("extension");
    core_lib::db::bootstrap(&registry).await.expect("bootstrap");
    let owner = Uuid::new_v4();
    let operation = identity::provision_company(
        &registry,
        owner,
        "https://issuer.test",
        "payment-runs-company",
        &ProvisionCompanyRequest {
            organization: OrganizationTarget::New {
                name: "Aster Group".into(),
            },
            entity_display_name: "Aster Studio".into(),
            preferences: Preferences {
                base_currency: "INR".into(),
                country: "IN".into(),
                fiscal_year_start_month: 4,
                business_type: "service".into(),
            },
            accounting_timezone: "UTC".into(),
            country_pack_version: None,
        },
    )
    .await
    .expect("provision");
    let tenant = operation.result_tenant_id.expect("tenant");
    let entity = operation.result_entity_id.expect("entity");
    let mut world = World {
        admin,
        name,
        router: core_lib::app_router_with(Some(registry.clone())),
        registry,
        seq: AtomicU32::new(1),
        tenant,
        entity,
        book: Uuid::nil(),
        owner,
        token: token(owner, tenant),
        funding: Uuid::new_v4(),
        fees: Uuid::new_v4(),
        bank: Uuid::new_v4(),
        import: Uuid::new_v4(),
        vendors: Vec::new(),
    };
    world.book = id(&world
        .sql("SELECT primary_book_id FROM legal_entity_profile")
        .await[0]["primary_book_id"]);
    let (funding, fees, bank, import) = (world.funding, world.fees, world.bank, world.import);
    let command = Uuid::new_v4();
    world
        .exec(&format!(
            "INSERT INTO chart_of_accounts \
             (id, account_number, account_name, account_type, current_balance, is_active) \
             VALUES ('{funding}','1991','Test bank','ASSET',0,true), \
                    ('{fees}','6991','Test fees','EXPENSE',0,true); \
             INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, display_name, \
             currency, external_ref_masked, connector, posting_role, ledger_account_id, status, \
             opened_command_id, opened_by_kind, opened_by_id) \
             VALUES ('{bank}','{entity}','bank','Test bank','INR','xxxx','MANUAL','LEDGER', \
             '{funding}','ACTIVE','{command}','USER','{owner}'); \
             INSERT INTO bank_imports (import_id, entity_id, bank_account_id, source_kind, \
             source_name, source_sha256, content, content_bytes, parser_name, parser_version, \
             mapping, status, staged_command_id, staged_by_kind, staged_by_id, committed_at) \
             VALUES ('{import}','{entity}','{bank}','CSV','seed','{:064x}','\\x00',1,'csv',1, \
             '{{}}','COMMITTED','{command}','USER','{owner}',NOW())",
            import.as_u128()
        ))
        .await;
    world
        .run(
            "banking.account.store_details",
            json!({"bank_account_id": bank, "account_number": OUR_ACCOUNT,
                   "routing_code": OUR_IFSC, "account_holder": "Aster Studio Pvt Ltd"}),
        )
        .await;
    for (name, account) in [
        ("Supply Co", "50100000000011"),
        ("Harbour Properties", "50100000000022"),
        ("Northwind Telecom", "50100000000033"),
    ] {
        let vendor = world.vendor(name, account).await;
        world.vendors.push(vendor);
    }
    Some(world)
}

impl World {
    async fn finish(self) {
        let World {
            admin,
            name,
            registry,
            router,
            ..
        } = self;
        drop((registry, router));
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }

    fn next(&self) -> u32 {
        self.seq.fetch_add(1, Ordering::SeqCst)
    }

    async fn scoped(&self) -> sea_orm::DatabaseTransaction {
        let tx = self.registry.tenant_pool.begin().await.unwrap();
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            schema_name(self.tenant)
        ))
        .await
        .unwrap();
        tx
    }

    async fn sql(&self, query: &str) -> Vec<Value> {
        let tx = self.scoped().await;
        let rows = tx
            .query_all(Statement::from_string(
                DatabaseBackend::Postgres,
                format!("SELECT to_jsonb(t)::text AS j FROM ({query}) t"),
            ))
            .await
            .unwrap_or_else(|e| panic!("{query}: {e}"));
        tx.commit().await.unwrap();
        rows.iter()
            .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
            .collect()
    }

    async fn exec(&self, script: &str) {
        let tx = self.scoped().await;
        tx.execute_unprepared(script)
            .await
            .unwrap_or_else(|e| panic!("{script}: {e}"));
        tx.commit().await.unwrap();
    }

    async fn count(&self, from: &str) -> i64 {
        self.sql(&format!("SELECT COUNT(*) AS n FROM {from}")).await[0]["n"]
            .as_i64()
            .unwrap()
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("responds");
        let (parts, body) = response.into_parts();
        let bytes = body.collect().await.unwrap().to_bytes().to_vec();
        (parts.status, parts.headers, bytes)
    }

    fn request(&self, token: &str, method: &str, path: &str) -> axum::http::request::Builder {
        Request::builder()
            .method(method)
            .uri(format!("/api/v2/finance/{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("x-entity-id", self.entity.to_string())
            .header("x-book-id", self.book.to_string())
    }

    async fn read(&self, path: &str) -> Value {
        let request = self
            .request(&self.token, "GET", &format!("reads/{path}"))
            .body(Body::empty())
            .unwrap();
        let (status, _, bytes) = self.send(request).await;
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    async fn command_as(
        &self,
        token: &str,
        op: &str,
        key: &str,
        payload: Value,
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let request = self
            .request(token, "POST", &format!("commands/{op}"))
            .body(Body::from(
                json!({"idempotency_key": key, "payload": payload}).to_string(),
            ))
            .unwrap();
        self.send(request).await
    }

    async fn try_run(&self, op: &str, payload: Value) -> (StatusCode, Value) {
        let key = format!("{op}-{}", self.next());
        let (status, _, bytes) = self.command_as(&self.token, op, &key, payload).await;
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    /// The result of a command that must succeed.
    async fn run(&self, op: &str, payload: Value) -> Value {
        let (status, body) = self.try_run(op, payload).await;
        assert_eq!(status, StatusCode::OK, "{op}: {body}");
        assert_eq!(body["state"], "SUCCEEDED", "{op}: {body}");
        body["receipt"]["result"].clone()
    }

    /// The reason a command that must be refused gives.
    async fn refused(&self, op: &str, payload: Value) -> String {
        let (status, body) = self.try_run(op, payload).await;
        assert!(!status.is_success(), "{op}: {status} {body}");
        // Some modules say that the refusal came from their command.
        body["error"]["reason"]
            .as_str()
            .unwrap_or_else(|| panic!("{op}: {body}"))
            .trim_start_matches("command:")
            .to_string()
    }

    // --- what a run is made of ---------------------------------------------

    async fn vendor(&self, name: &str, account: &str) -> Vendor {
        let party = self
            .run(
                "commercial.party.create",
                json!({"display_name": name, "party_kind": "ORGANIZATION", "external_ref": null,
                       "notes": "", "roles": ["VENDOR"], "addresses": [], "channels": [],
                       "tax_identities": []}),
            )
            .await;
        let sealed = self
            .run(
                "commercial.bank_detail.store",
                json!({"account_number": account, "routing_code": VENDOR_IFSC,
                       "account_holder": name}),
            )
            .await;
        let payee = self
            .run(
                "commercial.beneficiary.register",
                json!({"party_id": party["party_id"], "label": "Main", "currency": "INR",
                       "account_display": sealed["account_display"],
                       "secret_ref": sealed["secret_ref"], "evidence_id": null}),
            )
            .await;
        Vendor {
            party: id(&party["party_id"]),
            payee: id(&payee["beneficiary_id"]),
            account: account.to_string(),
        }
    }

    /// An issued bill; its payable's id.
    async fn bill(&self, vendor: &Vendor, cents: i64) -> Uuid {
        let today = today();
        let draft = self
            .run(
                "commercial.document.draft",
                json!({"kind": "BILL", "party_id": vendor.party, "book_id": self.book,
                       "series_id": null, "currency": "INR", "payment_terms_id": null,
                       "due_date": today, "original_header_id": null,
                       "independent_credit_reason": null, "doc_discount_percent": null,
                       "doc_discount_amount": null, "memo": "Goods", "source_channel": "WEB",
                       "lines": [{"catalog_item_id": null, "description": "Goods",
                                  "quantity": "1", "unit_price": money(cents),
                                  "uom_code": null, "discount_percent": null,
                                  "tax_code": null, "tax_mode": null, "account_id": self.fees,
                                  "dimension_set_id": null, "source_line_ref": null}]}),
            )
            .await;
        self.run(
            "commercial.document.issue",
            json!({"header_id": draft["header_id"],
                   "expected_version": draft["row_version"].as_i64().unwrap_or(1),
                   "series_id": null, "book_id": self.book, "accounting_date": today,
                   "issue_date": today, "approval_id": null, "rate_version_id": null}),
        )
        .await;
        id(&self
            .sql(&format!(
                "SELECT open_item_id FROM ap_open_items WHERE origin_header_id = '{}'",
                draft["header_id"].as_str().unwrap()
            ))
            .await[0]["open_item_id"])
    }

    async fn prepared(&self, vendor: &Vendor, bills: &[(Uuid, i64)], date: NaiveDate) -> Uuid {
        let result = self
            .run(
                "payments.prepare",
                json!({"party_id": vendor.party, "book_id": self.book,
                       "targets": bills.iter().map(|(id, cents)| json!({
                           "open_item_id": id, "amount": money(*cents)})).collect::<Vec<_>>(),
                       "beneficiary_id": vendor.payee, "funding_account_id": self.funding,
                       "value_date": date, "connector": "LIVE"}),
            )
            .await;
        id(&result["intent_id"])
    }

    async fn approved(&self, vendor: &Vendor, bills: &[(Uuid, i64)], date: NaiveDate) -> Uuid {
        let intent = self.prepared(vendor, bills, date).await;
        self.run(
            "payments.approve",
            json!({"intent_id": intent, "decision": "APPROVE", "reason": null}),
        )
        .await;
        intent
    }

    /// A bill of `cents` and an approved payment of all of it.
    async fn payment(&self, vendor: usize, cents: i64) -> (Uuid, Uuid) {
        let vendor = &self.vendors[vendor];
        let bill = self.bill(vendor, cents).await;
        (bill, self.approved(vendor, &[(bill, cents)], today()).await)
    }

    fn create_payload(&self, intents: &[Uuid], format: &str) -> Value {
        json!({"book_id": self.book, "bank_account_id": self.bank, "pay_date": today(),
               "format": format, "intent_ids": intents})
    }

    async fn create(&self, intents: &[Uuid], format: &str) -> Value {
        self.run("payments.run.create", self.create_payload(intents, format))
            .await
    }

    async fn export(&self, run: &Value) -> Value {
        self.run("payments.run.export", at(run)).await
    }

    async fn download(&self, run: &Value) -> (axum::http::HeaderMap, Vec<u8>) {
        let key = format!("download-{}", self.next());
        let payload = json!({"run_id": run["run_id"]});
        let (status, headers, bytes) = self
            .command_as(&self.token, "payments.run.download", &key, payload)
            .await;
        let shown = String::from_utf8_lossy(&bytes).into_owned();
        assert_eq!(status, StatusCode::OK, "{shown}");
        (headers, bytes)
    }

    /// A money-out statement line awaiting review.
    async fn line(&self, cents: i64, booked: NaiveDate, text: &str) -> Uuid {
        let (line, row) = (Uuid::new_v4(), Uuid::new_v4());
        let (import, entity, bank) = (self.import, self.entity, self.bank);
        let index = self.next();
        self.exec(&format!(
            "INSERT INTO bank_import_rows (staged_row_id, import_id, entity_id, bank_account_id, \
             row_index, source_row_key, raw, status) \
             VALUES ('{row}','{import}','{entity}','{bank}',{index},'{:064x}','{{}}','COMMITTED'); \
             INSERT INTO bank_statement_lines (bank_line_id, import_id, staged_row_id, entity_id, \
             bank_account_id, source_row_key, line_fingerprint, booking_date, amount, currency, \
             direction, description, raw, commit_command_id) \
             VALUES ('{line}','{import}','{row}','{entity}','{bank}','{:064x}','{:064x}', \
             '{booked}',{},'INR','DEBIT','{text}','{{}}','{}')",
            row.as_u128(),
            line.as_u128(),
            line.as_u128(),
            money(cents),
            Uuid::new_v4(),
        ))
        .await;
        line
    }

    fn confirm_payload(&self, line: Uuid, paid: &Value) -> Value {
        json!({"bank_line_id": line, "book_id": self.book, "payment_run_line_id": paid})
    }

    async fn owed(&self, bill: Uuid) -> String {
        self.sql(&format!(
            "SELECT open_amount::text AS owed FROM ap_open_items WHERE open_item_id = '{bill}'"
        ))
        .await[0]["owed"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Every text a table outside the vault holds, joined.
    async fn everything_written(&self) -> String {
        let tables = self
            .sql(&format!(
                "SELECT table_name FROM information_schema.tables \
                 WHERE table_schema = '{}' AND table_type = 'BASE TABLE' \
                   AND table_name <> 'bank_detail_secrets'",
                schema_name(self.tenant)
            ))
            .await;
        let mut out = String::new();
        for table in tables {
            let name = table["table_name"].as_str().unwrap();
            for row in self
                .sql(&format!("SELECT t::text AS row FROM \"{name}\" t"))
                .await
            {
                out.push_str(row["row"].as_str().unwrap_or_default());
                out.push('\n');
            }
        }
        out
    }
}

fn today() -> NaiveDate {
    chrono::Utc::now().date_naive()
}

/// The run a command changes, at the version read.
fn at(run: &Value) -> Value {
    json!({"run_id": run["run_id"], "expected_version": run["row_version"]})
}

fn line_for(run: &Value, intent: Uuid) -> &Value {
    run["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["intent_id"] == json!(intent))
        .unwrap_or_else(|| panic!("{intent}: {run}"))
}

fn total(run: &Value) -> Decimal {
    run["control_total"].as_str().unwrap().parse().unwrap()
}

/// Run `CASES` generated cases of one property against one world.
fn property<S, F>(strategy: S, check: F)
where
    S: Strategy,
    F: for<'a> Fn(&'a World, S::Value) -> futures::future::BoxFuture<'a, ()>,
{
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let _vault = runtime.block_on(VAULT.read());
    let Some(world) = runtime.block_on(world()) else {
        return;
    };
    let mut runner = TestRunner::new(Config {
        cases: CASES,
        max_shrink_iters: 8,
        failure_persistence: None,
        ..Config::default()
    });
    let outcome = runner.run(&strategy, |value| {
        runtime.block_on(check(&world, value));
        Ok(())
    });
    runtime.block_on(world.finish());
    outcome.expect("the property holds");
}

// ---------------------------------------------------------------------------
// properties
// ---------------------------------------------------------------------------

/// Property 1: a run's count and control total equal those of the intents in
/// it, after any removals and through export; the per-vendor totals add up to
/// the same.
///
/// Validates: Requirements 1.4, 1.5
#[test]
fn property_1_a_runs_total_is_the_sum_of_its_payments() {
    let strategy = (
        prop::collection::vec((0usize..3, 1i64..90_000_000), 1..5),
        prop::collection::vec(any::<prop::sample::Index>(), 0..3),
        any::<bool>(),
    );
    property(strategy, |w, (payments, removals, export)| {
        Box::pin(async move {
            let mut live = Vec::new();
            for (vendor, cents) in payments {
                let (_, intent) = w.payment(vendor, cents).await;
                live.push((intent, cents));
            }
            let ids: Vec<Uuid> = live.iter().map(|(i, _)| *i).collect();
            let mut run = w.create(&ids, "IN_NEFT_RTGS_CSV").await;
            let check = |run: &Value, live: &[(Uuid, i64)]| {
                let sum = Decimal::new(live.iter().map(|(_, c)| c).sum(), 2);
                assert_eq!(total(run), sum, "{run}");
                assert_eq!(run["line_count"], json!(live.len()));
                let vendors: Decimal = run["vendors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v["total"].as_str().unwrap().parse::<Decimal>().unwrap())
                    .sum();
                assert_eq!(vendors, sum);
            };
            check(&run, &live);
            for removal in removals {
                if live.is_empty() {
                    break;
                }
                let (intent, _) = live.remove(removal.index(live.len()));
                let mut payload = at(&run);
                payload["line_id"] = line_for(&run, intent)["line_id"].clone();
                run = w.run("payments.run.remove_line", payload).await;
                check(&run, &live);
            }
            if live.is_empty() {
                let reason = w.refused("payments.run.export", at(&run)).await;
                assert_eq!(reason, "run_is_empty");
            } else if export {
                run = w.export(&run).await;
                check(&run, &live);
                let (_, file) = w.download(&run).await;
                let text = String::from_utf8(file).unwrap();
                assert_eq!(text.lines().count(), live.len() + 1);
            }
        })
    });
}

/// Property 2: an intent is in at most one open run, whatever order runs are
/// created, cancelled and exported in, also when two are created at once.
///
/// Validates: Requirements 1.2, 1.3
#[test]
fn property_2_a_payment_is_in_at_most_one_open_run() {
    let strategy = (
        1i64..50_000,
        prop::collection::vec(0usize..4, 1..6),
        any::<bool>(),
    );
    property(strategy, |w, (cents, steps, export_last)| {
        Box::pin(async move {
            let (_, shared) = w.payment(0, cents).await;
            let mut open: Option<Value> = None;
            for step in steps {
                match step {
                    // Two at once: exactly one gets it, or none when it is taken.
                    0 => {
                        let (_, other) = w.payment(1, cents).await;
                        let a = w.create_payload(&[shared], "PAIN_001_001_03");
                        let b = w.create_payload(&[other, shared], "PAIN_001_001_03");
                        let op = "payments.run.create";
                        let (a, b) = tokio::join!(w.try_run(op, a), w.try_run(op, b));
                        let won: Vec<Value> = [a, b]
                            .into_iter()
                            .filter(|(status, _)| status.is_success())
                            .map(|(_, body)| body["receipt"]["result"].clone())
                            .collect();
                        assert_eq!(won.len(), usize::from(open.is_none()));
                        open = open.or(won.into_iter().next());
                    }
                    1 | 2 => {
                        let payload = w.create_payload(&[shared], "PAIN_001_001_03");
                        let (status, body) = w.try_run("payments.run.create", payload).await;
                        assert_eq!(status.is_success(), open.is_none(), "{body}");
                        if status.is_success() {
                            open = Some(body["receipt"]["result"].clone());
                        }
                    }
                    _ => {
                        if let Some(run) = open.take() {
                            w.run("payments.run.cancel", at(&run)).await;
                        }
                    }
                }
                let in_runs = w
                    .count(&format!(
                        "payment_run_lines l JOIN payment_runs r USING (run_id) \
                         WHERE l.intent_id = '{shared}' AND l.state IN ('INCLUDED','IN_FILE') \
                           AND r.status IN ('DRAFT','EXPORTED')"
                    ))
                    .await;
                assert_eq!(in_runs, i64::from(open.is_some()));
            }
            // Exported, it is in no other run either.
            if let (true, Some(run)) = (export_last, open) {
                w.export(&run).await;
                let payload = w.create_payload(&[shared], "PAIN_001_001_03");
                let reason = w.refused("payments.run.create", payload).await;
                assert_eq!(reason, format!("payment_not_available:{shared}"));
            }
        })
    });
}

/// Property 5: a confirmed payment is booked once, for exactly its bills; a
/// returned one books nothing and frees them; while it is in the file its bills
/// cannot be cleared any other way.
///
/// Validates: Requirements 3.1, 3.2, 3.5, 3.6
#[test]
fn property_5_a_payment_is_booked_once_and_only_from_a_statement_line() {
    let strategy = (
        prop::collection::vec((2i64..90_000, 0i64..5_000), 1..3),
        any::<bool>(),
        any::<bool>(),
    );
    property(strategy, |w, (bills, returned, same_key)| {
        Box::pin(async move {
            // One payment of part or all of each bill.
            let vendor = &w.vendors[0];
            let mut targets = Vec::new();
            for (cents, left) in &bills {
                let bill = w.bill(vendor, cents + left).await;
                targets.push((bill, *cents, *left));
            }
            let pays: Vec<(Uuid, i64)> = targets.iter().map(|(b, c, _)| (*b, *c)).collect();
            let sum: i64 = pays.iter().map(|(_, c)| c).sum();
            let intent = w.approved(vendor, &pays, today()).await;
            let run = w.create(&[intent], "PAIN_001_001_03").await;
            let journals = w.count("book_journals").await;
            let payments = w.count("payment_records").await;
            let run = w.export(&run).await;
            let paid = line_for(&run, intent)["line_id"].clone();
            let run_id = run["run_id"].as_str().unwrap();

            // In the file: nothing is booked, and no other path clears a bill.
            let (bill, cents, left) = targets[0];
            let blocked = format!("in_payment_file:{run_id}");
            let other = json!({
                "source_ref": format!("other-{}", w.next()), "amount": money(left + 1),
                "currency": "INR", "party_id": vendor.party, "book_id": w.book,
                "funding_account_id": w.funding, "accounting_date": today(),
                "channel": "MANUAL", "evidence_id": null, "provider_source": null,
                "beneficiary_id": null,
                "targets": [{"open_item_id": bill, "amount": money(left + 1)}],
            });
            let reason = w.refused("payments.payment.record", other).await;
            assert!(reason.ends_with(&blocked), "{reason}");
            assert_eq!(w.count("book_journals").await, journals);
            assert_eq!(w.owed(bill).await, money(cents + left));

            if returned {
                let run = w
                    .run(
                        "payments.run.mark_returned",
                        json!({"line_id": paid, "reason": "Account closed"}),
                    )
                    .await;
                assert_eq!(run["status"], "CLOSED");
                assert_eq!(run["lines"][0]["state"], "RETURNED");
                assert_eq!(w.count("book_journals").await, journals);
                assert_eq!(w.count("payment_records").await, payments);
                for (bill, cents, left) in &targets {
                    assert_eq!(w.owed(*bill).await, money(cents + left));
                }
                // Payable again.
                w.approved(vendor, &pays, today()).await;
                return;
            }

            let line = w.line(sum, today(), "NEFT OUT").await;
            let op = "banking.line.categorize";
            let key = format!("confirm-{}", w.next());
            let payload = w.confirm_payload(line, &paid);
            let mut first = None;
            for attempt in 0..2 {
                let key = if attempt == 0 || same_key {
                    key.clone()
                } else {
                    format!("{key}-again")
                };
                let (status, _, bytes) = w.command_as(&w.token, op, &key, payload.clone()).await;
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(status, StatusCode::OK, "{body}");
                let journal = body["receipt"]["result"]["journal_id"].clone();
                assert_eq!(*first.get_or_insert(journal.clone()), journal);
            }
            assert_eq!(w.count("book_journals").await, journals + 1);
            assert_eq!(w.count("payment_records").await, payments + 1);
            for (bill, _, left) in &targets {
                assert_eq!(w.owed(*bill).await, money(*left));
            }
            let run = w.read(&format!("payments/get_run?run_id={run_id}")).await;
            assert_eq!(run["status"], "CLOSED");
            assert_eq!(run["lines"][0]["state"], "PAID");
            assert_eq!(run["lines"][0]["bank_line_id"], json!(line));
            let moved = w
                .sql(&format!(
                    "SELECT SUM(credit_amount - debit_amount)::text AS out \
                     FROM book_journal_lines WHERE journal_id = '{}' AND account_id = '{}'",
                    first.unwrap().as_str().unwrap(),
                    w.funding
                ))
                .await;
            let out: Decimal = moved[0]["out"].as_str().unwrap().parse().unwrap();
            assert_eq!(out, Decimal::new(sum, 2));
        })
    });
}

// ---------------------------------------------------------------------------
// examples
// ---------------------------------------------------------------------------

/// Requirements 1.1, 2.2 to 2.7, 3.3, 3.4: the whole life of a run of three
/// payments, and no account number anywhere but in the file.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_goes_from_approved_payments_to_confirmed_ones() {
    let _vault = VAULT.read().await;
    let Some(w) = world().await else { return };
    let mut logs = String::new();
    let (_, small) = w.payment(0, 1_250_050).await;
    let (_, large) = w.payment(1, 25_000_000).await;
    let (_, twin) = w.payment(2, 1_250_050).await;

    let groups = w.read("payments/run_candidates").await["groups"].clone();
    assert_eq!(groups.as_array().unwrap().len(), 1, "{groups}");
    let group = &groups[0];
    assert_eq!(group["bank_account_id"], json!(w.bank));
    assert_eq!(group["count"], 3);
    assert_eq!(group["total"], money(27_500_100));
    assert_eq!(group["vendors"].as_array().unwrap().len(), 3);
    logs.push_str(&groups.to_string());

    let run = w.create(&[small, large, twin], "PAIN_001_001_03").await;
    assert_eq!(run["status"], "DRAFT");
    assert_eq!(line_for(&run, small)["method"], "NEFT");
    assert_eq!(line_for(&run, large)["method"], "RTGS");
    assert_eq!(line_for(&run, small)["payee_account"], "****0011");
    let left = w.read("payments/run_candidates").await["groups"].clone();
    assert_eq!(left, json!([]));
    // A payment in a run is released by the run, not on its own.
    let reason = w
        .refused(
            "payments.release",
            json!({"intent_id": small, "book_id": w.book, "accounting_date": today()}),
        )
        .await;
    assert!(reason.contains("in_payment_run:"), "{reason}");
    // Nothing to download yet, and a stale version changes nothing.
    let reason = w
        .refused("payments.run.download", json!({"run_id": run["run_id"]}))
        .await;
    assert_eq!(reason, "run_not_exported:DRAFT");
    let stale = json!({"run_id": run["run_id"], "expected_version": 9});
    assert!(w
        .refused("payments.run.export", stale)
        .await
        .contains("payment_runs"));

    let journals = w.count("book_journals").await;
    let exported = w.export(&run).await;
    logs.push_str(&exported.to_string());
    assert_eq!(exported["status"], "EXPORTED");
    assert_eq!(w.count("book_journals").await, journals);
    assert_eq!(
        w.count("external_effects WHERE state <> 'CANCELLED'").await,
        0,
        "a file payment leaves nothing a provider could send"
    );
    assert_eq!(
        w.count("approvals WHERE state = 'APPROVED' AND consumed_command_id IS NULL")
            .await,
        0
    );

    // The file holds exactly the run, and downloads the same after the payee
    // and our own details have moved on.
    let (headers, file) = w.download(&exported).await;
    assert_eq!(headers["content-type"], "application/xml; charset=utf-8");
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(
        headers["x-file-sha256"].to_str().unwrap(),
        exported["file_sha256"].as_str().unwrap()
    );
    assert!(headers["content-disposition"]
        .to_str()
        .unwrap()
        .contains(exported["file_name"].as_str().unwrap()));
    let doc = xml::parse(&file).expect("well formed");
    let body = doc.root.child("CstmrCdtTrfInitn").unwrap();
    assert_eq!(body.text_at(&["GrpHdr", "NbOfTxs"]), Some("3"));
    assert_eq!(body.text_at(&["GrpHdr", "CtrlSum"]), Some("275001.00"));
    let text = String::from_utf8(file.clone()).unwrap();
    for (nth, vendor) in w.vendors.iter().enumerate() {
        let written = text.matches(vendor.account.as_str()).count();
        assert_eq!(written, 1, "vendor {nth}");
    }
    assert!(text.contains(OUR_ACCOUNT) && text.contains(OUR_IFSC));
    let moved = w
        .run(
            "commercial.bank_detail.store",
            json!({"account_number": "777700001111", "routing_code": VENDOR_IFSC,
                   "account_holder": "Someone Else"}),
        )
        .await;
    w.run(
        "commercial.beneficiary.revise",
        json!({"beneficiary_id": w.vendors[0].payee, "expected_revision": 1, "label": null,
               "currency": null, "account_display": moved["account_display"],
               "secret_ref": moved["secret_ref"], "status": null, "reason": "New bank",
               "evidence_id": null}),
    )
    .await;
    w.run(
        "banking.account.store_details",
        json!({"bank_account_id": w.bank, "account_number": "888800002222",
               "routing_code": OUR_IFSC}),
    )
    .await;
    assert_eq!(w.download(&exported).await.1, file);

    // Two payments of one amount: the reference in the line tells them apart.
    let reference = |intent| {
        line_for(&exported, intent)["payment_reference"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let text = format!("NEFT/{}/SUPPLY CO", reference(small));
    let named = w.line(1_250_050, today(), &text).await;
    let plain = w.line(25_000_000, today(), "RTGS OUTWARD").await;
    let queue = w.read("banking/review_queue?limit=200").await["items"].clone();
    let suggestions = |line: Uuid| {
        queue
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["bank_line_id"] == json!(line))
            .unwrap()["payment_suggestions"]
            .clone()
    };
    let named_for = suggestions(named);
    assert_eq!(named_for.as_array().unwrap().len(), 1, "{named_for}");
    assert_eq!(named_for[0]["by_reference"], true);
    assert_eq!(named_for[0]["party_name"], "Supply Co");
    assert_eq!(
        named_for[0]["payment_run_line_id"],
        line_for(&exported, small)["line_id"]
    );
    assert_eq!(suggestions(plain)[0]["by_reference"], false);

    // The same seen from the payments: what is waiting, and the line for each.
    let waiting = w.read("payments/list_waiting").await["items"].clone();
    let waiting = waiting.as_array().unwrap();
    assert_eq!(waiting.len(), 3, "{waiting:#?}");
    let lines_for = |intent: Uuid| {
        let found = waiting
            .iter()
            .find(|i| i["intent_id"] == json!(intent))
            .unwrap();
        assert_eq!(found["run_id"], exported["run_id"]);
        assert_eq!(found["bank_account_name"], "Test bank");
        found["bank_lines"].as_array().unwrap().clone()
    };
    assert_eq!(lines_for(small).len(), 1);
    assert_eq!(lines_for(small)[0]["bank_line_id"], json!(named));
    assert_eq!(lines_for(small)[0]["by_reference"], true);
    assert_eq!(lines_for(large)[0]["bank_line_id"], json!(plain));
    assert!(lines_for(twin).is_empty(), "the line names another payment");
    let first = w.read("payments/list_waiting?limit=2").await;
    let rest = w
        .read(&format!(
            "payments/list_waiting?limit=2&cursor={}",
            first["next_cursor"].as_str().unwrap()
        ))
        .await;
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    assert_eq!(rest["items"].as_array().unwrap().len(), 1);
    assert!(rest["next_cursor"].is_null());

    // Filing it as an expense would record the money twice: refused by hand, and
    // for a bank rule.
    let filed = json!({"bank_line_id": plain, "book_id": w.book, "account_id": w.fees,
                       "memo": "Rent"});
    let reason = w.refused("banking.line.categorize", filed.clone()).await;
    let large_line = line_for(&exported, large)["line_id"].as_str().unwrap();
    assert_eq!(reason, format!("confirms_payment_run:{large_line}"));
    let rule = w
        .run(
            "banking.rule.upsert",
            json!({"name": "Rent", "direction": "OUT", "text_op": "CONTAINS",
                   "text_value": "outward", "account_id": w.fees, "auto_apply": true}),
        )
        .await;
    let applied = w
        .run(
            "banking.rule.apply",
            json!({"book_id": w.book,
                   "lines": [{"bank_line_id": plain, "rule_id": rule["rule_id"]}]}),
        )
        .await;
    assert!(
        applied["lines"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("confirms_payment_run:"),
        "{applied}"
    );

    // A line confirms only a payment of its own amount.
    let reason = w
        .refused(
            "banking.line.categorize",
            w.confirm_payload(plain, &line_for(&exported, small)["line_id"]),
        )
        .await;
    assert_eq!(reason, "payment_amount_differs");
    for (line, intent) in [(named, small), (plain, large)] {
        let payload = w.confirm_payload(line, &line_for(&exported, intent)["line_id"]);
        logs.push_str(&w.run("banking.line.categorize", payload).await.to_string());
    }
    let run_path = format!(
        "payments/get_run?run_id={}",
        exported["run_id"].as_str().unwrap()
    );
    let open = w.read(&run_path).await;
    assert_eq!(open["status"], "EXPORTED");
    let waiting = w.read("payments/list_waiting").await["items"].clone();
    assert_eq!(waiting.as_array().unwrap().len(), 1, "{waiting}");
    assert_eq!(waiting[0]["intent_id"], json!(twin));
    assert_eq!(open["paid_count"], 2);
    let closed = w
        .run(
            "payments.run.mark_returned",
            json!({"line_id": line_for(&exported, twin)["line_id"], "reason": "Name mismatch"}),
        )
        .await;
    assert_eq!(closed["status"], "CLOSED");
    // A closed run's file can still be fetched, and is still the same.
    assert_eq!(w.download(&exported).await.1, file);
    assert_eq!(
        w.count("command_receipts WHERE operation = 'payments.run.download'")
            .await,
        3
    );

    logs.push_str(&w.everything_written().await);
    let numbers = w.vendors.iter().map(|v| v.account.as_str());
    for number in numbers.chain([OUR_ACCOUNT, "777700001111", "888800002222"]) {
        assert!(!logs.contains(number), "{number} is outside the vault");
    }
    w.finish().await;
}

/// Seal an account: `(secret_ref, account_display)`.
async fn seal(w: &World, account: &str, holder: Option<&str>) -> (Value, Value) {
    let sealed = w
        .run(
            "commercial.bank_detail.store",
            json!({"account_number": account, "routing_code": VENDOR_IFSC,
                   "account_holder": holder}),
        )
        .await;
    (
        sealed["secret_ref"].clone(),
        sealed["account_display"].clone(),
    )
}

/// Make a payee say what the commands would refuse, as a row written before
/// they compared it might.
async fn force(w: &World, script: &str) {
    w.exec(&format!(
        "ALTER TABLE beneficiary_details DISABLE TRIGGER USER; \
         ALTER TABLE parties DISABLE TRIGGER USER; {script}; \
         ALTER TABLE beneficiary_details ENABLE TRIGGER USER; \
         ALTER TABLE parties ENABLE TRIGGER USER"
    ))
    .await;
}

/// A payee shows the account sealed behind it, whoever saves it.
#[tokio::test(flavor = "multi_thread")]
async fn a_payee_shows_only_the_account_sealed_behind_it() {
    let _vault = VAULT.read().await;
    let Some(w) = world().await else { return };
    let (one, one_shown) = seal(&w, "50100000001234", None).await;
    let (two, two_shown) = seal(&w, "50100000009876", None).await;
    let payee = |shown: &Value, secret_ref: &Value| {
        json!({"party_id": w.vendors[0].party, "label": "Second", "currency": "INR",
               "account_display": shown, "secret_ref": secret_ref, "evidence_id": null})
    };
    let register = "commercial.beneficiary.register";
    let reason = w.refused(register, payee(&one_shown, &two)).await;
    assert_eq!(reason, "payee_account_mismatch");
    let unknown = json!(format!("bds_{:032x}", 7));
    for nothing in [unknown, json!("vault:elsewhere")] {
        let reason = w.refused(register, payee(&one_shown, &nothing)).await;
        assert_eq!(reason, "payee_details_not_in_vault");
    }
    let made = w.run(register, payee(&one_shown, &one)).await;

    let id = made["beneficiary_id"].as_str().unwrap().to_string();
    let change = |shown: Value, secret_ref: Value| {
        json!({"beneficiary_id": id, "expected_revision": 1, "label": null, "currency": null,
               "account_display": shown, "secret_ref": secret_ref, "status": null,
               "reason": "New bank", "evidence_id": null})
    };
    let revise = "commercial.beneficiary.revise";
    for wrong in [
        change(two_shown.clone(), Value::Null),
        change(one_shown.clone(), two.clone()),
    ] {
        assert_eq!(w.refused(revise, wrong).await, "payee_account_mismatch");
    }
    // Only the new details: what it shows follows them.
    w.run(revise, change(Value::Null, two)).await;
    let shown = w
        .sql(&format!(
            "SELECT account_display FROM beneficiary_details WHERE beneficiary_id = '{id}'"
        ))
        .await;
    assert_eq!(shown[0]["account_display"], two_shown);
    w.finish().await;
}

/// A payment made by hand needs no payee, and one whose details are not in the
/// vault does not stop it: the approver sees how it was paid, and so do the
/// books. A payment that goes in a bank file is checked as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_payment_by_hand_says_how_it_was_paid() {
    let _vault = VAULT.read().await;
    let Some(w) = world().await else { return };
    let vendor = &w.vendors[0];
    let bill = w.bill(vendor, 10_000).await;
    let prepare = |bill: Uuid, change: Value| {
        let mut payload = json!({"party_id": vendor.party, "book_id": w.book,
               "targets": [{"open_item_id": bill, "amount": money(10_000)}],
               "beneficiary_id": null, "funding_account_id": w.funding,
               "value_date": today(), "connector": "SANDBOX"});
        for (name, value) in change.as_object().unwrap() {
            payload[name] = value.clone();
        }
        payload
    };
    for (change, reason) in [
        (json!({}), "paid_by_required"),
        (json!({"paid_by": "CHEQUE"}), "cheque_number_required"),
        (
            json!({"paid_by": "CHEQUE", "paid_reference": "  "}),
            "cheque_number_required",
        ),
        (
            json!({"paid_by": "UPI", "paid_reference": "9".repeat(65)}),
            "paid_reference_invalid",
        ),
        (json!({"connector": "LIVE"}), "beneficiary_required"),
        (
            json!({"connector": "LIVE", "beneficiary_id": vendor.payee, "paid_by": "CASH"}),
            "paid_by_is_for_hand_payments",
        ),
    ] {
        let said = w.refused("payments.prepare", prepare(bill, change)).await;
        assert_eq!(said, reason);
    }

    // The payee's details were never in the vault, as in books kept before it.
    let payees = format!("commercial/list_beneficiaries?party_id={}", vendor.party);
    assert_eq!(w.read(&payees).await["items"][0]["details_stored"], true);
    force(
        &w,
        &format!(
            "UPDATE beneficiary_details SET secret_ref = 'vault:elsewhere' \
             WHERE beneficiary_id = '{}'",
            vendor.payee
        ),
    )
    .await;
    assert_eq!(w.read(&payees).await["items"][0]["details_stored"], false);
    let with_payee = json!({"beneficiary_id": vendor.payee, "connector": "LIVE"});
    let said = w
        .refused("payments.prepare", prepare(bill, with_payee))
        .await;
    assert_eq!(said, "payee_details_not_in_vault");

    // How it was prepared, what the person adds as they pay, and what the books
    // say after.
    let cheque = json!({"paid_by": "CHEQUE", "paid_reference": " 004512 "});
    let upi = json!({"paid_by": "UPI", "beneficiary_id": vendor.payee});
    let silent = json!({"beneficiary_id": vendor.payee});
    for (change, given, method, reference) in [
        (cheque, json!(null), "CHEQUE", json!("004512")),
        (upi, json!("UPI-7781"), "UPI", json!("UPI-7781")),
        (json!({"paid_by": "CASH"}), json!(null), "CASH", json!(null)),
        (silent, json!(null), "MANUAL", json!(null)),
    ] {
        let bill = w.bill(vendor, 10_000).await;
        let prepared = w
            .run("payments.prepare", prepare(bill, change.clone()))
            .await;
        let intent = &prepared["intent_id"];
        let preview = &prepared["preview"];
        assert_eq!(preview["payee_account"], json!(null), "{preview}");
        assert_eq!(
            preview["paid_by"],
            change.get("paid_by").cloned().unwrap_or_default()
        );
        w.run(
            "payments.approve",
            json!({"intent_id": intent, "decision": "APPROVE", "reason": null}),
        )
        .await;
        let release = |reference: &Value| {
            json!({"intent_id": intent, "book_id": w.book, "accounting_date": today(),
                   "paid_reference": reference})
        };
        if method == "CHEQUE" {
            assert_eq!(preview["paid_reference"], "004512");
            let said = w
                .refused("payments.release", release(&json!("004513")))
                .await;
            assert_eq!(said, "paid_reference_already_given");
        }
        let done = w.run("payments.release", release(&given)).await;
        assert_eq!(done["lifecycle"], "RELEASED_SANDBOX", "{done}");
        let payment = done["payment_id"].as_str().unwrap();
        let one = w
            .read(&format!("settlements/get_payment?payment_id={payment}"))
            .await;
        let listed = w.read("settlements/list_payments?direction=MADE").await;
        let row = listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["payment_id"] == payment)
            .unwrap_or_else(|| panic!("{listed}"));
        for shown in [&one, row] {
            assert_eq!(shown["method"], method, "{shown}");
            assert_eq!(shown["reference"], reference, "{shown}");
        }
    }
    let found = w
        .read("settlements/list_payments?direction=MADE&q=UPI-7781")
        .await;
    assert_eq!(found["items"].as_array().unwrap().len(), 1, "{found}");
    w.finish().await;
}

/// The approver is shown the account and the name the file will state, and a
/// payee that says something else is stopped at every step.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_approver_saw_is_what_the_file_pays() {
    let _vault = VAULT.read().await;
    let Some(w) = world().await else { return };
    let vendor = &w.vendors[0];
    let prepare = |bill: Uuid| {
        json!({"party_id": vendor.party, "book_id": w.book,
               "targets": [{"open_item_id": bill, "amount": money(10_000)}],
               "beneficiary_id": vendor.payee, "funding_account_id": w.funding,
               "value_date": today(), "connector": "LIVE"})
    };
    let approve =
        |intent: &Value| json!({"intent_id": intent, "decision": "APPROVE", "reason": null});

    // The same name in other letters is no difference; another name is said.
    let bill = w.bill(vendor, 10_000).await;
    let prepared = w.run("payments.prepare", prepare(bill)).await;
    let preview = &prepared["preview"];
    assert_eq!(preview["payee_account"], "****0011");
    assert_eq!(preview["payee_name"], "Supply Co");
    assert_eq!(preview["payee_name_differs"], false);
    let (other, _) = seal(&w, "50100000004321", Some("Somebody Else")).await;
    w.run(
        "commercial.beneficiary.revise",
        json!({"beneficiary_id": vendor.payee, "expected_revision": 1, "label": null,
               "currency": null, "account_display": null, "secret_ref": other, "status": null,
               "reason": "New bank", "evidence_id": null}),
    )
    .await;
    // Prepared for the old account: not approved for the new one.
    let reason = w
        .refused("payments.approve", approve(&prepared["intent_id"]))
        .await;
    assert_eq!(reason, "beneficiary_moved");
    let bill = w.bill(vendor, 10_000).await;
    let prepared = w.run("payments.prepare", prepare(bill)).await;
    let preview = &prepared["preview"];
    assert_eq!(preview["payee_account"], "****4321");
    assert_eq!(preview["payee_name"], "Somebody Else");
    assert_eq!(preview["vendor_name"], "Supply Co");
    assert_eq!(preview["payee_name_differs"], true);

    // A row that shows another account than it pays: refused at approval...
    let shows = |account: &str| {
        format!(
            "UPDATE beneficiary_details SET account_display = '{account}' \
             WHERE beneficiary_id = '{}'",
            vendor.payee
        )
    };
    force(&w, &shows("****0011")).await;
    let payload = approve(&prepared["intent_id"]);
    let reason = w.refused("payments.approve", payload.clone()).await;
    assert_eq!(reason, "payee_account_mismatch");
    let reason = w.refused("payments.prepare", prepare(bill)).await;
    assert_eq!(reason, "payee_account_mismatch");
    force(&w, &shows("****4321")).await;
    w.run("payments.approve", payload).await;
    let intent = id(&prepared["intent_id"]);

    // ...when candidates are listed and a run is made...
    force(&w, &shows("****0011")).await;
    let listed = w.read("payments/run_candidates").await["groups"][0]["intents"][0].clone();
    assert_eq!(listed["problem"], "payee_account_mismatch", "{listed}");
    let payload = w.create_payload(&[intent], "PAIN_001_001_03");
    let reason = w.refused("payments.run.create", payload).await;
    assert_eq!(reason, format!("payee_account_mismatch:{intent}"));
    force(&w, &shows("****4321")).await;
    let run = w.create(&[intent], "PAIN_001_001_03").await;
    assert_eq!(line_for(&run, intent)["payee_name"], "Somebody Else");
    assert_eq!(line_for(&run, intent)["payee_name_differs"], true);

    // ...and at export.
    force(&w, &shows("****0011")).await;
    let reason = w.refused("payments.run.export", at(&run)).await;
    assert!(reason.contains("payee_account_mismatch"), "{reason}");
    force(&w, &shows("****4321")).await;
    let exported = w.export(&run).await;
    let (_, file) = w.download(&exported).await;
    assert!(String::from_utf8(file).unwrap().contains("Somebody Else"));

    // With no holder sealed the file uses the vendor's name, as approved.
    let (plain, _) = seal(&w, "50100000005555", None).await;
    let second = &w.vendors[1];
    w.run(
        "commercial.beneficiary.revise",
        json!({"beneficiary_id": second.payee, "expected_revision": 1, "label": null,
               "currency": null, "account_display": null, "secret_ref": plain, "status": null,
               "reason": "New bank", "evidence_id": null}),
    )
    .await;
    let (_, intent) = w.payment(1, 20_000).await;
    let run = w.create(&[intent], "PAIN_001_001_03").await;
    force(
        &w,
        &format!(
            "UPDATE parties SET display_name = 'Renamed Since' WHERE party_id = '{}'",
            second.party
        ),
    )
    .await;
    let reason = w.refused("payments.run.export", at(&run)).await;
    assert!(reason.contains("payee_name_changed"), "{reason}");
    w.finish().await;
}

/// From the check of a payee until its file is written, the payee stays as it
/// was: a change waits for the export.
#[tokio::test(flavor = "multi_thread")]
async fn a_payee_cannot_change_while_its_file_is_written() {
    let _vault = VAULT.read().await;
    let Some(w) = world().await else { return };
    let (bill, intent) = w.payment(0, 10_000).await;
    let run = w.create(&[intent], "PAIN_001_001_03").await;
    let (moved, _) = seal(&w, "50100000007777", Some("Supply Co")).await;
    let change = json!({"beneficiary_id": w.vendors[0].payee, "expected_revision": 1,
        "label": null, "currency": null, "account_display": null, "secret_ref": moved,
        "status": null, "reason": "New bank", "evidence_id": null});

    // Hold the bill, so that the export stops after it has checked the payee.
    let hold = w.scoped().await;
    hold.execute_unprepared(&format!(
        "SELECT 1 FROM ap_open_items WHERE open_item_id = '{bill}' FOR UPDATE"
    ))
    .await
    .unwrap();
    let meanwhile = async {
        let mut waiting = 0;
        for _ in 0..200 {
            waiting = w
                .sql(
                    "SELECT COUNT(*) AS n FROM pg_stat_activity \
                     WHERE datname = current_database() AND wait_event_type = 'Lock'",
                )
                .await[0]["n"]
                .as_i64()
                .unwrap();
            if waiting > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(waiting > 0, "the export never reached the bill");
        let early = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            w.try_run("commercial.beneficiary.revise", change.clone()),
        )
        .await;
        assert!(
            early.is_err(),
            "the payee changed under the export: {early:?}"
        );
        hold.commit().await.unwrap();
    };
    let (exported, ()) = tokio::join!(w.export(&run), meanwhile);
    let (_, file) = w.download(&exported).await;
    let text = String::from_utf8(file).unwrap();
    assert!(text.contains(&w.vendors[0].account) && !text.contains("50100000007777"));
    w.run("commercial.beneficiary.revise", change).await;
    w.finish().await;
}

/// Requirement 2.2: export names every payment that cannot go, and changes
/// nothing at all.
#[tokio::test(flavor = "multi_thread")]
async fn an_export_is_all_or_nothing_and_says_why() {
    let _vault = VAULT.read().await;
    let Some(w) = world().await else { return };
    let (_, fine) = w.payment(0, 10_000).await;
    let (_, moved) = w.payment(1, 20_000).await;
    let (held_bill, held) = w.payment(2, 30_000).await;
    // Two approved payments of one bill: only one can be in a file.
    let bill = w.bill(&w.vendors[0], 40_000).await;
    let once = w.approved(&w.vendors[0], &[(bill, 40_000)], today()).await;
    let twice = w.approved(&w.vendors[0], &[(bill, 39_999)], today()).await;
    let all = [fine, moved, held, once, twice];
    let run = w.create(&all, "IN_NEFT_RTGS_CSV").await;

    w.run(
        "commercial.beneficiary.revise",
        json!({"beneficiary_id": w.vendors[1].payee, "expected_revision": 1,
               "label": "Renamed", "currency": null, "account_display": null,
               "secret_ref": null, "status": null, "reason": "x", "evidence_id": null}),
    )
    .await;
    w.exec(&format!(
        "UPDATE ap_open_items SET hold_state = 'ON_HOLD', hold_reason = 'Dispute', \
         row_version = row_version + 1 WHERE open_item_id = '{held_bill}'"
    ))
    .await;
    let before = w
        .sql("SELECT intent_id, lifecycle, row_version FROM payment_intents ORDER BY 1")
        .await;
    let reason = w.refused("payments.run.export", at(&run)).await;
    let named: BTreeSet<String> = reason
        .strip_prefix("lines_not_exportable:")
        .unwrap_or_else(|| panic!("{reason}"))
        .split(';')
        .map(str::to_string)
        .collect();
    let line = |intent| line_for(&run, intent)["line_id"].as_str().unwrap();
    let has = |intent, why: &str| {
        named
            .iter()
            .any(|n| n.starts_with(line(intent)) && n.contains(why))
    };
    assert!(has(moved, "beneficiary_moved"), "{reason}");
    assert!(has(held, "bill_on_hold"), "{reason}");
    assert!(has(once, "bill_already_being_paid"), "{reason}");
    assert!(has(twice, "bill_already_being_paid"), "{reason}");
    assert_eq!(named.len(), 4, "{reason}");
    assert_eq!(
        w.sql("SELECT intent_id, lifecycle, row_version FROM payment_intents ORDER BY 1")
            .await,
        before
    );
    let shown = w
        .read(&format!(
            "payments/get_run?run_id={}",
            run["run_id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(shown, run);

    // Without them the rest goes, and the removed ones are free again.
    let mut run = run;
    for intent in [moved, held, twice] {
        let mut payload = at(&run);
        payload["line_id"] = json!(line_for(&run, intent)["line_id"]);
        run = w.run("payments.run.remove_line", payload).await;
    }
    let run = w.export(&run).await;
    assert_eq!(run["line_count"], 2);
    assert_eq!(total(&run), Decimal::new(50_000, 2));
    let left = w.read("payments/run_candidates").await["groups"][0]["intents"].clone();
    let problems: BTreeSet<(String, String)> = left
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            let text = |k: &str| i[k].as_str().unwrap_or("none").to_string();
            (text("intent_id"), text("problem"))
        })
        .collect();
    assert_eq!(
        problems,
        BTreeSet::from([
            (moved.to_string(), "payee_changed".to_string()),
            (held.to_string(), "bill_on_hold".to_string()),
            (twice.to_string(), "bill_already_being_paid".to_string()),
        ])
    );
    // The bill in the file has no room for the other payment, nor for a void.
    let payload = w.create_payload(&[twice], "IN_NEFT_RTGS_CSV");
    let reason = w.refused("payments.run.create", payload).await;
    assert_eq!(reason, format!("bill_already_being_paid:{twice}"));
    let header = w
        .sql(&format!(
            "SELECT h.header_id, h.row_version FROM ap_open_items i \
             JOIN commercial_headers_v2 h ON h.header_id = i.origin_header_id \
             WHERE i.open_item_id = '{bill}'"
        ))
        .await[0]
        .clone();
    let reason = w
        .refused(
            "commercial.document.void",
            json!({"header_id": header["header_id"], "expected_version": header["row_version"],
                   "reason": "Mistake", "book_id": w.book, "accounting_date": today(),
                   "approval_id": null}),
        )
        .await;
    assert!(reason.contains("in_payment_file:"), "{reason}");
    w.finish().await;
}

/// Requirements 1.2, 1.6 and 2.3: what cannot go in a run is refused by name.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_takes_only_approved_payments_of_its_account_and_date() {
    let _vault = VAULT.read().await;
    let Some(w) = world().await else { return };
    let op = "payments.run.create";
    let format = "PAIN_001_001_03";
    let (_, fine) = w.payment(0, 10_000).await;
    let bill = w.bill(&w.vendors[1], 10_000).await;
    let waiting = w.prepared(&w.vendors[1], &[(bill, 10_000)], today()).await;
    let later = w
        .approved(&w.vendors[1], &[(bill, 10_000)], today() + Days::new(3))
        .await;
    let past = w
        .approved(&w.vendors[1], &[(bill, 10_000)], today() - Days::new(1))
        .await;
    let runs = w.count("payment_runs").await;
    let nobody = Uuid::new_v4();
    for (intents, expected) in [
        (vec![], "payments_required".to_string()),
        (vec![fine, fine], "payment_named_twice".to_string()),
        (
            vec![fine, waiting],
            format!("payment_not_available:{waiting}"),
        ),
        (vec![fine, later], format!("other_pay_date:{later}")),
        (vec![fine, past], format!("pay_date_passed:{past}")),
        (vec![nobody], format!("payment_intents:{nobody}")),
    ] {
        let reason = w.refused(op, w.create_payload(&intents, format)).await;
        assert!(reason.contains(&expected), "{expected}: {reason}");
    }
    let many: Vec<Uuid> = (0..101).map(|_| Uuid::new_v4()).collect();
    let reason = w.refused(op, w.create_payload(&many, format)).await;
    assert!(reason.contains("batch_too_large"), "{reason}");
    let reason = w.refused(op, w.create_payload(&[fine], "MT103")).await;
    assert!(reason.contains("unknown_value"), "{reason}");
    assert_eq!(w.count("payment_runs").await, runs);
    w.finish().await;
}

/// Requirements 2.1 and 4.1: releasing is a person's own act, and each step
/// needs its own capability.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_person_who_may_release_exports_or_downloads() {
    let _vault = VAULT.read().await;
    let Some(w) = world().await else { return };
    let (_, intent) = w.payment(0, 10_000).await;
    let run = w.create(&[intent], "PAIN_001_001_03").await;
    let run_id = id(&run["run_id"]);
    let version = run["row_version"].as_i64().unwrap();
    let scopes: Vec<String> = OWNER_SCOPES.iter().map(|s| s.to_string()).collect();
    let selection = RequestSelection {
        entity_id: Some(w.entity),
        book_id: Some(w.book),
        correlation_id: None,
        causation_id: None,
    };

    // A service principal, even one given every capability a person has.
    let principal = identity::register_service_principal(
        &w.registry,
        w.owner,
        w.entity,
        "Robot",
        &scopes,
        "store:payment-runs-robot",
        None,
    )
    .await
    .expect("service principal");
    w.registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.entity_memberships SET role = 'COMPANY_OWNER' \
             WHERE service_principal_id = '{}'",
            principal.id
        ))
        .await
        .unwrap();
    let robot = resolve_worker(&w.registry, principal.id, w.tenant, &selection)
        .await
        .expect("worker context");
    assert!(robot.has_capability("payment:release"));
    // The owner's own token, used by an MCP client.
    let mcp = resolve_mcp(
        &w.registry,
        &core_lib::auth::TenantContext {
            user_id: w.owner.to_string(),
            tenant_id: w.tenant.to_string(),
            schema_name: schema_name(w.tenant),
            scopes,
        },
        &selection,
    )
    .await
    .expect("mcp context");
    let refuses = |ctx: ResolvedExecutionContext| {
        let registry = w.registry.clone();
        async move {
            let export = payment_runs::export(&registry, &ctx, "x", run_id, version).await;
            assert_eq!(export.err().unwrap().reason(), "person_required");
            let file = payment_runs::download(&registry, &ctx, "y", run_id).await;
            assert_eq!(file.err().unwrap().reason(), "person_required");
        }
    };
    refuses(robot).await;
    refuses(mcp).await;

    // A clerk prepares payments and may group them, but not release them.
    let clerk = Uuid::new_v4();
    let granted = OWNER_SCOPES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    w.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{clerk}','{clerk}@runs.test','!external-auth','',''); \
             INSERT INTO global_catalog.entity_memberships (entity_id,user_id,role,granted_scopes) \
             VALUES ('{}','{clerk}','DATA_ENTRY',ARRAY[{granted}]::text[])",
            w.entity
        ))
        .await
        .unwrap();
    let clerk = token(clerk, w.tenant);
    let (status, _, bytes) = w
        .command_as(&clerk, "payments.run.export", "clerk", at(&run))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(String::from_utf8_lossy(&bytes).contains("payment:release"));
    let (status, _, _) = w
        .command_as(&clerk, "payments.run.cancel", "clerk-2", at(&run))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(w.count("payment_runs WHERE status = 'EXPORTED'").await, 0);
    w.finish().await;
}

/// Requirements 2.5 and 2.6: with no vault key, or without our own account's
/// details, nothing is exported and nothing changes.
#[tokio::test(flavor = "multi_thread")]
async fn export_fails_closed_without_the_vault_or_our_own_details() {
    let _vault = VAULT.write().await;
    let Some(w) = world().await else { return };
    let (_, intent) = w.payment(0, 10_000).await;
    let run = w.create(&[intent], "PAIN_001_001_03").await;
    std::env::remove_var(VAULT_ENV);
    let without_key = w.refused("payments.run.export", at(&run)).await;
    set_vault_key();
    assert!(without_key.contains("bank_detail_vault"), "{without_key}");

    w.exec("UPDATE bank_accounts SET secret_ref = NULL, row_version = row_version + 1")
        .await;
    let reason = w.refused("payments.run.export", at(&run)).await;
    assert_eq!(reason, "paying_account_details_missing");
    w.run(
        "banking.account.store_details",
        json!({"bank_account_id": w.bank, "account_number": OUR_ACCOUNT,
               "routing_code": "NOTANIFSC"}),
    )
    .await;
    let reason = w.refused("payments.run.export", at(&run)).await;
    assert_eq!(reason, "paying_account:ifsc_invalid");
    let shown = w
        .read(&format!(
            "payments/get_run?run_id={}",
            run["run_id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(shown["status"], "DRAFT");
    assert_eq!(shown["row_version"], run["row_version"]);
    w.finish().await;
}
