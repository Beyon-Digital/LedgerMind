//! Database-backed proofs for payroll (spec `.kiro/specs/payroll-india/`,
//! sections 12 to 14): a register prepared elsewhere becomes the month's
//! journal, salaries are paid once through payment runs, and nothing about
//! anybody's pay leaves payroll.
//!
//! Runs against ANY reachable Postgres, like `workspace_defaults_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test payroll_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::{Datelike, NaiveDate};
use core_lib::config::{DbTarget, Settings};
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{resolve_mcp, RequestSelection};
use core_lib::finance::identity::{self, OrganizationTarget, ProvisionCompanyRequest};
use core_lib::finance::payment_runs::files::Format;
use core_lib::finance::payroll::{access, pay};
use core_lib::workspaces::{schema_name, Preferences, OWNER_SCOPES};
use http_body_util::BodyExt;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use rust_decimal::Decimal;
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "payroll-test-secret";
const CASES: u32 = 100;
const VAULT_ENV: &str = "FINANCE_SECRETS_KEY";
/// Names no other text in a workspace holds.
const PEOPLE: [(&str, &str); 3] = [
    ("E-01", "Quillfeather Asha"),
    ("E-02", "Zimmerbund Ravi"),
    ("E-03", "Oxhallow Meera"),
];
/// Payroll's accounts, by role.
const ACCOUNTS: [(&str, &str); 9] = [
    ("SALARY_EXPENSE", "5801"),
    ("EMPLOYER_PF_EXPENSE", "5802"),
    ("EMPLOYER_ESI_EXPENSE", "5803"),
    ("SALARY_PAYABLE", "2801"),
    ("PF_PAYABLE", "2802"),
    ("ESI_PAYABLE", "2803"),
    ("PT_PAYABLE", "2804"),
    ("TDS_SALARY_PAYABLE", "2805"),
    ("OTHER_DEDUCTIONS_PAYABLE", "2806"),
];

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
    bank: Uuid,
    /// Employee ids, in the order of [`PEOPLE`].
    employees: Vec<Uuid>,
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
        eprintln!("payroll_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
        return None;
    };
    // Every test writes the same value, so a concurrent set cannot differ.
    std::env::set_var("JWT_SIGNING_SECRET", SECRET);
    std::env::set_var(VAULT_ENV, STANDARD.encode([7u8; 32]));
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
    let name = format!("lm_pay_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
        "payroll-company",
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
        bank: Uuid::new_v4(),
        employees: Vec::new(),
    };
    world.book = id(&world
        .sql("SELECT primary_book_id FROM legal_entity_profile")
        .await[0]["primary_book_id"]);
    let (funding, bank, command) = (Uuid::new_v4(), world.bank, Uuid::new_v4());
    world
        .exec(&format!(
            "INSERT INTO chart_of_accounts \
             (id, account_number, account_name, account_type, current_balance, is_active) \
             VALUES ('{funding}','1991','Test bank','ASSET',0,true); \
             INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, display_name, \
             currency, external_ref_masked, connector, posting_role, ledger_account_id, status, \
             opened_command_id, opened_by_kind, opened_by_id) \
             VALUES ('{bank}','{entity}','bank','Test bank','INR','xxxx','MANUAL','LEDGER', \
             '{funding}','ACTIVE','{command}','USER','{owner}')"
        ))
        .await;
    world
        .run(
            "banking.account.store_details",
            json!({"bank_account_id": bank, "account_number": "001122334455667",
                   "routing_code": "ICIC0000001", "account_holder": "Aster Studio Pvt Ltd"}),
        )
        .await;
    let accounts: Vec<Value> = ACCOUNTS
        .iter()
        .map(|(role, number)| {
            json!({"role": role, "account_number": number, "account_name": format!("Payroll {role}")})
        })
        .collect();
    world
        .run(
            "payroll.settings.save",
            json!({"expected_revision": 0, "accounts": accounts, "bank_account_id": bank}),
        )
        .await;
    world
        .run(
            "payroll.employee.enroll",
            json!({"employees": PEOPLE.iter().map(|(code, name)| {
                json!({"code": code, "name": name})
            }).collect::<Vec<_>>()}),
        )
        .await;
    for (at, employee) in world.items("payroll/employees").await.iter().enumerate() {
        let sealed = world
            .run(
                "commercial.bank_detail.store",
                json!({"account_number": format!("5010000000001{at}"),
                       "routing_code": "HDFC0001234", "account_holder": null}),
            )
            .await;
        let payee = world
            .run(
                "commercial.beneficiary.register",
                json!({"party_id": employee["party_id"], "label": "Salary", "currency": "INR",
                       "account_display": sealed["account_display"],
                       "secret_ref": sealed["secret_ref"], "evidence_id": null}),
            )
            .await;
        world
            .run(
                "payroll.employee.revise",
                json!({"employee_id": employee["employee_id"], "expected_revision": 1,
                       "effective_from": today(), "beneficiary_id": payee["beneficiary_id"]}),
            )
            .await;
        world.employees.push(id(&employee["employee_id"]));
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
        assert_eq!(status, StatusCode::OK, "{}", body["error"]);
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
        assert_eq!(status, StatusCode::OK, "{op}: {}", body["error"]);
        assert_eq!(body["state"], "SUCCEEDED", "{op}: {}", body["error"]);
        body["receipt"]["result"].clone()
    }

    /// The reason a command that must be refused gives.
    async fn refused(&self, op: &str, payload: Value) -> String {
        let (status, body) = self.try_run(op, payload).await;
        assert!(!status.is_success(), "{op}: {status}");
        body["error"]["reason"]
            .as_str()
            .unwrap_or_else(|| panic!("{op}: {}", body["error"]))
            .to_string()
    }

    /// A money-out statement line awaiting review.
    async fn line(&self, cents: i64, booked: NaiveDate, text: &str) -> Uuid {
        let (line, row) = (Uuid::new_v4(), Uuid::new_v4());
        let (import, entity, bank) = (Uuid::new_v4(), self.entity, self.bank);
        let index = self.next();
        let (owner, command) = (self.owner, Uuid::new_v4());
        self.exec(&format!(
            "INSERT INTO bank_imports (import_id, entity_id, bank_account_id, source_kind, \
             source_name, source_sha256, content, content_bytes, parser_name, parser_version, \
             mapping, status, staged_command_id, staged_by_kind, staged_by_id, committed_at) \
             VALUES ('{import}','{entity}','{bank}','CSV','seed','{:064x}','\\x00',1,'csv',1, \
             '{{}}','COMMITTED','{command}','USER','{owner}',NOW()); \
             INSERT INTO bank_import_rows (staged_row_id, import_id, entity_id, bank_account_id, \
             row_index, source_row_key, raw, status) \
             VALUES ('{row}','{import}','{entity}','{bank}',{index},'{:064x}','{{}}','COMMITTED'); \
             INSERT INTO bank_statement_lines (bank_line_id, import_id, staged_row_id, entity_id, \
             bank_account_id, source_row_key, line_fingerprint, booking_date, amount, currency, \
             direction, description, raw, commit_command_id) \
             VALUES ('{line}','{import}','{row}','{entity}','{bank}','{:064x}','{:064x}', \
             '{booked}',{},'INR','DEBIT','{text}','{{}}','{}')",
            import.as_u128(),
            row.as_u128(),
            line.as_u128(),
            line.as_u128(),
            money(cents),
            Uuid::new_v4(),
        ))
        .await;
        line
    }

    async fn account(&self, number: &str) -> Uuid {
        id(&self
            .sql(&format!(
                "SELECT id FROM chart_of_accounts WHERE account_number = '{number}'"
            ))
            .await[0]["id"])
    }

    async fn items(&self, path: &str) -> Vec<Value> {
        self.read(path).await["items"].as_array().unwrap().clone()
    }

    /// What a member of `role` gets for a read.
    async fn read_as(&self, token: &str, path: &str) -> (StatusCode, String) {
        let request = self
            .request(token, "GET", &format!("reads/{path}"))
            .body(Body::empty())
            .unwrap();
        let (status, _, bytes) = self.send(request).await;
        (status, String::from_utf8(bytes).unwrap())
    }

    async fn member(&self, role: &str) -> String {
        let user = Uuid::new_v4();
        let scopes = OWNER_SCOPES
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",");
        self.registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{user}','{user}@payroll.test','!external-auth','',''); \
                 INSERT INTO global_catalog.entity_memberships \
                 (entity_id,user_id,role,granted_scopes) \
                 VALUES ('{}','{user}','{role}',ARRAY[{scopes}]::text[])",
                self.entity
            ))
            .await
            .expect("member");
        token(user, self.tenant)
    }

    // --- a month's payroll ---------------------------------------------------

    async fn read_file(&self, content: &str) -> Value {
        self.run(
            "payroll.register.read",
            json!({"month": this_month(), "file_name": "register.csv", "content": content}),
        )
        .await
    }

    /// Read, confirm and accept a register; the draft run.
    async fn accepted(&self, content: &str) -> Value {
        let read = self.read_file(content).await;
        let mapped = self.run("payroll.register.map", mapping(&read)).await;
        let shown = self
            .read(&format!(
                "payroll/register?register_id={}",
                string(&read["register_id"])
            ))
            .await;
        assert_eq!(shown["can_accept"], true, "{}", shown["checks"]);
        self.run("payroll.register.accept", register_at(&mapped))
            .await
    }

    async fn run_now(&self, run_id: &Value) -> Value {
        self.read(&format!("payroll/run?run_id={}", string(run_id)))
            .await
    }

    /// Take a draft run to posted, each step at the version the last one gave.
    async fn posted(&self, run_id: &Value) -> Value {
        let draft = self.run_now(run_id).await;
        let submitted = self.run("payroll.run.submit", at(&draft)).await;
        let mut decide = at(&submitted);
        decide["approve"] = json!(true);
        let approved = self.run("payroll.run.decide", decide).await;
        let posted = self.run("payroll.run.post", at(&approved)).await;
        assert_eq!(posted["state"], "POSTED");
        self.run_now(run_id).await
    }

    async fn reverse(&self, run: &Value) -> Value {
        let mut payload = at(run);
        payload["reason"] = json!("Wrong month");
        self.run("payroll.run.reverse", payload).await
    }

    /// The balance of each payroll account, debit above zero.
    async fn balances(&self) -> BTreeMap<String, Decimal> {
        self.sql(
            "SELECT c.account_number AS number, \
                    COALESCE(SUM(l.debit_amount - l.credit_amount), 0)::text AS balance \
               FROM chart_of_accounts c \
               LEFT JOIN book_journal_lines l ON l.account_id = c.id \
              WHERE c.account_number LIKE '28%' OR c.account_number LIKE '58%' \
                 OR c.account_number = '1991' \
              GROUP BY 1",
        )
        .await
        .iter()
        .map(|r| (string(&r["number"]), string(&r["balance"]).parse().unwrap()))
        .collect()
    }

    async fn outstanding(&self) -> Vec<(Decimal, Decimal)> {
        self.items("payroll/outstanding")
            .await
            .iter()
            .map(|o| {
                let of = |key: &str| string(&o[key]).parse::<Decimal>().unwrap();
                (of("outstanding"), of("in_payment_run"))
            })
            .collect()
    }

    /// Every table's rows as text, by table name.
    async fn everything_written(&self) -> BTreeMap<String, String> {
        let tables = self
            .sql(&format!(
                "SELECT table_name FROM information_schema.tables \
                 WHERE table_schema = '{}' AND table_type = 'BASE TABLE'",
                schema_name(self.tenant)
            ))
            .await;
        let mut out = BTreeMap::new();
        for table in tables {
            let name = string(&table["table_name"]);
            let rows = self
                .sql(&format!("SELECT t::text AS row FROM \"{name}\" t"))
                .await;
            let text = rows
                .iter()
                .filter_map(|r| r["row"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            out.insert(name, text);
        }
        out
    }
}

fn string(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("text, got {value}"))
        .to_string()
}

fn today() -> NaiveDate {
    chrono::Utc::now().date_naive()
}

/// The month payroll is for: it has started, and its period is open.
fn this_month() -> String {
    today().format("%Y-%m").to_string()
}

fn month_end() -> NaiveDate {
    let first = today().with_day(1).unwrap();
    (first + chrono::Months::new(1)).pred_opt().unwrap()
}

/// The record a command changes, at the version read.
fn at(run: &Value) -> Value {
    json!({"run_id": run["run_id"], "expected_version": run["row_version"]})
}

fn register_at(register: &Value) -> Value {
    json!({"register_id": register["register_id"], "expected_version": register["row_version"]})
}

const HEADINGS: &str = "Code,Name,Basic,Allowances,PF,ESI,PT,TDS,Loan,Net,Employer PF,Employer ESI";

/// The columns of [`HEADINGS`], as a person confirms them.
fn mapping(read: &Value) -> Value {
    let mut payload = register_at(read);
    payload["heading_row"] = json!(1);
    payload["columns"] = json!({"employee_code": [0], "employee_name": [1], "gross": [2, 3],
        "pf_employee": [4], "esi_employee": [5], "professional_tax": [6], "income_tax": [7],
        "other_deductions": [8], "net": [9], "pf_employer": [10], "esi_employer": [11]});
    payload
}

/// One employee's pay in paise: basic, allowances, five deductions, and the
/// employer's PF and ESI.
type Cents = [i64; 9];

fn net(pay: &Cents) -> i64 {
    pay[0] + pay[1] - pay[2..7].iter().sum::<i64>()
}

/// The register of these employees.
fn register(pays: &[Cents]) -> String {
    let money = |cents: i64| Decimal::new(cents, 2).to_string();
    let mut out = format!("{HEADINGS}\n");
    for (pay, (code, name)) in pays.iter().zip(PEOPLE) {
        let mut cells = vec![code.to_string(), name.to_string()];
        cells.extend(pay[..7].iter().map(|c| money(*c)));
        cells.push(money(net(pay)));
        cells.extend(pay[7..].iter().map(|c| money(*c)));
        out.push_str(&cells.join(","));
        out.push('\n');
    }
    out
}

/// Pay whose net is above zero.
fn cents() -> impl Strategy<Value = Cents> {
    (
        1_000_001i64..9_000_000,
        0i64..900_000,
        proptest::array::uniform5(prop_oneof![1 => Just(0i64), 3 => 1i64..190_000]),
        (0i64..200_000, 0i64..90_000),
    )
        .prop_map(|(basic, more, kept, (pf, esi))| {
            [
                basic, more, kept[0], kept[1], kept[2], kept[3], kept[4], pf, esi,
            ]
        })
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

/// Property 29: for any register that adds up, the run's lines are its rows, the
/// journal holds each column's total on its account, each employee is owed their
/// net pay, and reversing leaves every payroll account at zero and the month
/// free.
/// Validates: Requirements 12.4, 12.6, 5.5, 5.7
#[test]
fn property_29_a_register_becomes_the_months_journal() {
    property(proptest::collection::vec(cents(), 1..=3), |w, pays| {
        Box::pin(async move {
            let accepted = w.accepted(&register(&pays)).await;
            let run = w.posted(&accepted["run_id"]).await;
            let lines = run["lines"].as_array().unwrap();
            assert_eq!(lines.len(), pays.len());
            for (line, pay) in lines.iter().zip(&pays) {
                assert_eq!(line["gross"], money(pay[0] + pay[1]));
                assert_eq!(line["net"], money(net(pay)));
                assert_eq!(line["income_tax"], money(pay[5]));
            }
            let sum = |of: &dyn Fn(&Cents) -> i64| Decimal::new(pays.iter().map(of).sum(), 2);
            let balances = w.balances().await;
            for (number, expected) in [
                ("5801", sum(&|p| p[0] + p[1])),
                ("5802", sum(&|p| p[7])),
                ("5803", sum(&|p| p[8])),
                ("2801", -sum(&net)),
                ("2802", -sum(&|p| p[2] + p[7])),
                ("2803", -sum(&|p| p[3] + p[8])),
                ("2804", -sum(&|p| p[4])),
                ("2805", -sum(&|p| p[5])),
                ("2806", -sum(&|p| p[6])),
            ] {
                assert_eq!(balances[number], expected, "{number}");
            }
            let owed = w.outstanding().await;
            for (at, (outstanding, held)) in owed.iter().enumerate() {
                let expected = pays.get(at).map_or(0, net);
                assert_eq!(*outstanding, Decimal::new(expected, 2));
                assert_eq!(*held, Decimal::ZERO);
            }
            // What is owed keeps its account.
            let mut settings =
                json!({"expected_revision": w.read("payroll/settings").await["revision"]});
            settings["accounts"] =
                json!([{"role": "SALARY_PAYABLE", "account_id": w.account("2802").await}]);
            let why = w.refused("payroll.settings.save", settings).await;
            assert_eq!(why, "account_still_owed_from:SALARY_PAYABLE");
            w.reverse(&run).await;
            assert!(w.balances().await.values().all(|b| b.is_zero()));
            assert!(w.outstanding().await.iter().all(|(o, _)| o.is_zero()));
        })
    });
}

/// What a person does with salaries, one after another.
#[derive(Debug, Clone)]
enum Step {
    /// A payment run for some of the employees (bit by bit), taken this far:
    /// draft, exported, one payment returned, recorded.
    Run(u8, u8, bool),
    /// Paid by hand: this employee, this share of what is free, in tenths.
    ByHand(usize, i64),
    /// Reverse the payment recorded this many before the last.
    Reverse(usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        3 => (1u8..8, 0u8..4, any::<bool>()).prop_map(|(who, far, apart)| Step::Run(who, far, apart)),
        2 => (0usize..3, 1i64..=12).prop_map(|(who, tenths)| Step::ByHand(who, tenths)),
        1 => (0usize..3).prop_map(Step::Reverse),
    ]
}

/// Property 30: for any sequence of payment runs, returned payments, payments
/// recorded by hand and reversals, what is paid and what is in open runs never
/// exceed what an employee was paid net, and the balance of salaries payable is
/// always what is still owed.
/// Validates: Requirements 13.1, 13.2, 7.1, 7.2, 7.5
#[test]
fn property_30_nobody_is_paid_more_than_they_are_owed() {
    let strategy = (
        proptest::collection::vec(cents(), 3),
        proptest::collection::vec(step(), 1..7),
    );
    property(strategy, |w, (pays, steps)| {
        Box::pin(async move {
            let accepted = w.accepted(&register(&pays)).await;
            let payroll = w.posted(&accepted["run_id"]).await;
            for step in steps {
                do_step(w, step).await;
                let owed = w.outstanding().await;
                for ((outstanding, held), pay) in owed.iter().zip(&pays) {
                    assert!(*outstanding >= Decimal::ZERO && held <= outstanding);
                    assert!(*outstanding <= Decimal::new(net(pay), 2));
                }
                let total: Decimal = owed.iter().map(|(o, _)| *o).sum();
                assert_eq!(w.balances().await["2801"], -total);
            }
            // Put everything back, so the next case starts with nothing owed.
            for run in w.items("payroll/pay_runs").await {
                match run["status"].as_str().unwrap() {
                    "DRAFT" => {
                        w.run("payments.run.cancel", at(&run)).await;
                    }
                    "EXPORTED" => return_lines(w, &run, usize::MAX).await,
                    _ => {}
                }
            }
            for payment in w.items("payroll/salary_payments").await {
                if payment["reversed_on"].is_null() {
                    reverse_payment(w, &payment).await;
                }
            }
            w.reverse(&payroll).await;
            assert!(w.balances().await.values().all(|b| b.is_zero()));
        })
    });
}

async fn reverse_payment(w: &World, payment: &Value) {
    w.run(
        "payroll.salary.reverse_payment",
        json!({"payment_id": payment["payment_id"], "reversed_on": today(),
               "reason": "Did not arrive"}),
    )
    .await;
}

/// The bank returns up to `most` payments of an exported salary run.
async fn return_lines(w: &World, run: &Value, most: usize) {
    let shown = w
        .read(&format!(
            "payroll/pay_run?run_id={}",
            string(&run["run_id"])
        ))
        .await;
    for line in shown["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["state"] == "IN_FILE")
        .take(most)
    {
        w.run(
            "payments.run.mark_returned",
            json!({"line_id": line["line_id"], "reason": "Account closed"}),
        )
        .await;
    }
}

async fn do_step(w: &World, step: Step) {
    let free: Vec<Decimal> = w
        .outstanding()
        .await
        .iter()
        .map(|(outstanding, held)| outstanding - held)
        .collect();
    match step {
        Step::Run(who, far, separately) => {
            let named: Vec<usize> = (0..3).filter(|at| who & (1 << at) != 0).collect();
            let payload = json!({"bank_account_id": w.bank, "pay_date": today(),
                "format": "IN_NEFT_RTGS_CSV",
                "employee_ids": named.iter().map(|at| w.employees[*at]).collect::<Vec<_>>()});
            if named.iter().any(|at| free[*at] <= Decimal::ZERO) {
                let why = w.refused("payroll.pay_run.create", payload).await;
                assert_eq!(why, "employee_not_payable:salary_not_owed");
                return;
            }
            let run = w.run("payroll.pay_run.create", payload).await;
            if far == 0 {
                return;
            }
            let run = w.run("payments.run.export", at(&run)).await;
            assert_eq!(run["status"], "EXPORTED");
            if far >= 2 {
                return_lines(w, &run, 1).await;
            }
            if far >= 3 && named.len() > 1 {
                w.run(
                    "payroll.salary.record_payment",
                    json!({"payment_run_id": run["run_id"], "paid_on": today(),
                           "separately": separately}),
                )
                .await;
            }
        }
        Step::ByHand(who, tenths) => {
            let amount = (free[who] * Decimal::new(tenths, 1)).round_dp(2);
            let payload = json!({"bank_account_id": w.bank, "paid_on": today(),
                "lines": [{"employee_id": w.employees[who],
                           "amount": core_lib::render::format_money(&amount)}]});
            if amount <= Decimal::ZERO {
                let why = w.refused("payroll.salary.record_payment", payload).await;
                assert_eq!(why, "amount_invalid");
            } else if amount > free[who] {
                let why = w.refused("payroll.salary.record_payment", payload).await;
                assert_eq!(why, "amount_exceeds_outstanding");
            } else {
                w.run("payroll.salary.record_payment", payload).await;
            }
        }
        Step::Reverse(before) => {
            let payments = w.items("payroll/salary_payments").await;
            let live: Vec<&Value> = payments
                .iter()
                .filter(|p| p["reversed_on"].is_null())
                .collect();
            if let Some(payment) = live.get(before) {
                reverse_payment(w, payment).await;
            }
        }
    }
}

/// Whether `text` holds the number, not as a part of a longer one.
fn holds_number(text: &str, number: &str) -> bool {
    text.match_indices(number)
        .any(|(at, _)| !text[..at].ends_with(|c: char| c.is_ascii_digit()))
}

/// Property 28: for any register taken from file to paid salaries and back, no
/// table outside payroll holds an employee's name or anybody's pay, only the
/// ledger holds a total, and no answer to a member without payroll holds either.
/// Validates: Requirements 14.3, 14.5, 14.6, 14.7
#[test]
fn property_28_nothing_about_pay_leaves_payroll() {
    let strategy = (proptest::collection::vec(cents(), 3), any::<bool>());
    property(strategy, |w, (pays, sent_back)| {
        Box::pin(async move {
            let accepted = w.accepted(&register(&pays)).await;
            let run_id = &accepted["run_id"];
            if sent_back {
                let draft = w.run_now(run_id).await;
                let mut decide = at(&w.run("payroll.run.submit", at(&draft)).await);
                decide["approve"] = json!(false);
                decide["note"] = json!(format!("{} is paid too much", PEOPLE[0].1));
                w.run("payroll.run.decide", decide).await;
            }
            let posted = w.posted(run_id).await;
            let pay_run = w
                .run(
                    "payroll.pay_run.create",
                    json!({"bank_account_id": w.bank, "pay_date": today(),
                           "format": "IN_NEFT_RTGS_CSV"}),
                )
                .await;
            w.run("payments.run.export", at(&pay_run)).await;
            w.run(
                "payroll.salary.record_payment",
                json!({"payment_run_id": pay_run["run_id"], "paid_on": today()}),
            )
            .await;

            // Every amount of one person that is not nothing, and the totals.
            let text = |cents: i64| Decimal::new(cents, 2).to_string();
            let own: Vec<String> = pays
                .iter()
                .flat_map(|p| [p[0], p[0] + p[1], net(p)])
                .map(text)
                .collect();
            let totals: Vec<String> = [
                pays.iter().map(|p| p[0] + p[1]).sum::<i64>(),
                pays.iter().map(net).sum(),
            ]
            .into_iter()
            .map(text)
            .collect();
            let ledger = [
                "book_journal_lines",
                "book_journals",
                "events",
                "outbox_events",
                "projected_ledger_entries",
            ];
            for (table, rows) in w.everything_written().await {
                // Payroll itself, the runs its reads show, the contact a name
                // belongs to, and sealed bank details.
                let ours = table.starts_with("payroll_")
                    || table.starts_with("payment_run")
                    || table.starts_with("part")
                    || table.starts_with("bank_detail")
                    || table.starts_with("beneficiary");
                if ours {
                    continue;
                }
                for (_, name) in PEOPLE {
                    assert!(!rows.contains(name), "{name} in {table}");
                }
                assert!(
                    !own.iter().any(|a| holds_number(&rows, a)),
                    "pay in {table}"
                );
                if !ledger.contains(&table.as_str()) {
                    let total = totals.iter().any(|a| holds_number(&rows, a));
                    assert!(!total, "a total in {table}");
                }
            }

            // A member who does everything in the books but payroll.
            let manager = w.member("FINANCE_MANAGER").await;
            let salary_run = string(&pay_run["run_id"]);
            // Named by place: some of these paths hold an id, which no log should.
            for (nth, path) in [
                "payroll/settings".to_string(),
                "payroll/employees".to_string(),
                "payroll/registers".to_string(),
                format!(
                    "payroll/register?register_id={}",
                    string(&accepted["register_id"])
                ),
                "payroll/runs".to_string(),
                format!("payroll/run?run_id={}", string(run_id)),
                "payroll/outstanding".to_string(),
                "payroll/pay_runs".to_string(),
                format!("payroll/pay_run?run_id={salary_run}"),
                "payroll/salary_payments".to_string(),
            ]
            .into_iter()
            .enumerate()
            {
                let (status, body) = w.read_as(&manager, &path).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{nth}: {}", body["error"]);
            }
            for path in [
                "payments/list_runs",
                "payments/list_waiting",
                "payments/run_candidates",
                "workflow/list_approvals",
                "workflow/list_work_items",
            ] {
                let (status, body) = w.read_as(&manager, path).await;
                assert_eq!(status, StatusCode::OK, "{path}: {}", body["error"]);
                assert!(!body.contains(&salary_run), "the salary run in {path}");
                for text in own.iter().chain(&totals) {
                    assert!(!holds_number(&body, text), "pay in {path}");
                }
            }
            let (status, _) = w
                .read_as(&manager, &format!("payments/get_run?run_id={salary_run}"))
                .await;
            assert_eq!(status, StatusCode::NOT_FOUND);

            for payment in w.items("payroll/salary_payments").await {
                if payment["reversed_on"].is_null() {
                    reverse_payment(w, &payment).await;
                }
            }
            w.reverse(&posted).await;
        })
    });
}

/// Requirement 12: what a person sees from file to draft, and what stops them.
#[tokio::test(flavor = "multi_thread")]
async fn a_register_is_confirmed_by_a_person_before_it_counts() {
    let Some(w) = world().await else { return };
    let good = register(&[[5_000_000, 0, 180_000, 0, 20_000, 0, 0, 195_000, 0]]);
    let read = w.read_file(&good).await;
    let path = format!(
        "payroll/register?register_id={}",
        string(&read["register_id"])
    );
    let shown = w.read(&path).await;
    assert_eq!(shown["state"], "READ");
    assert_eq!(shown["file"]["heading_row"], 1);
    assert_eq!(shown["file"]["suggested"]["net"], json!([9]));
    assert_eq!(
        shown["rows"],
        Value::Null,
        "nothing is read before a person confirms"
    );
    assert_eq!(
        w.refused("payroll.register.accept", register_at(&read))
            .await,
        "register_state:READ"
    );
    let mut missing = mapping(&read);
    missing["columns"].as_object_mut().unwrap().remove("net");
    assert_eq!(
        w.refused("payroll.register.map", missing).await,
        "column_required:net"
    );
    let mapped = w.run("payroll.register.map", mapping(&read)).await;
    let shown = w.read(&path).await;
    assert_eq!(shown["totals"]["net"], "48000.0000");
    assert_eq!(shown["can_accept"], true);
    // Two of ours are not in the file: worth a look, not a stop.
    let codes: Vec<&str> = shown["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["employee_missing", "employee_missing"]);
    let accepted = w.run("payroll.register.accept", register_at(&mapped)).await;
    assert_eq!(accepted["state"], "ACCEPTED");

    // A file of many people is far longer than any other field may be.
    let long = format!("{good}{}", "\n".repeat(20_000));
    let read = w.read_file(&long).await;
    w.run("payroll.register.discard", register_at(&read)).await;

    // The month is taken now, and a stranger or a wrong sum stops a file.
    let bad = good.replace("E-01", "E-77").replace("48000.00", "48000.01");
    let read = w.read_file(&bad).await;
    let mapped = w.run("payroll.register.map", mapping(&read)).await;
    let shown = w
        .read(&format!(
            "payroll/register?register_id={}",
            string(&read["register_id"])
        ))
        .await;
    assert_eq!(shown["can_accept"], false);
    let stops: Vec<&str> = shown["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["stops"] == true)
        .map(|c| c["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        stops,
        [
            "month_already_has_a_run",
            "net_does_not_add_up",
            "employee_unknown"
        ]
    );
    assert_eq!(
        w.refused("payroll.register.accept", register_at(&mapped))
            .await,
        "register_has_problems"
    );
    w.run("payroll.register.discard", register_at(&mapped))
        .await;
    let kept = w
        .sql("SELECT grid, layout FROM payroll_registers WHERE state = 'DISCARDED'")
        .await;
    let erased = json!({"grid": null, "layout": null});
    assert_eq!(kept, vec![erased.clone(), erased]);
    w.finish().await;
}

/// Requirements 5.1 to 5.4: the generic decision refuses a payroll run, a run
/// may be sent back and asked for again, and only the approved lines post.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_is_decided_in_payroll_and_only_there() {
    let Some(w) = world().await else { return };
    let accepted = w
        .accepted(&register(&[[5_000_000, 0, 0, 0, 0, 100_000, 0, 0, 0]]))
        .await;
    let run_id = &accepted["run_id"];
    let draft = w.run_now(run_id).await;
    assert_eq!(
        w.refused("payroll.run.post", at(&draft)).await,
        "run_state:DRAFT"
    );
    let submitted = w.run("payroll.run.submit", at(&draft)).await;
    let approval = w.run_now(run_id).await["approval_id"].clone();
    // Nobody asks for the next approval on terms of their own.
    let forged = w
        .refused(
            "workflow.approval.request",
            json!({"operation": "payroll.run.post", "contract_version": 1,
                   "bound_digest": "a".repeat(64), "request_nonce": 2,
                   "approver_spec": {"kind": "any_member"}, "policy_versions": {},
                   "impact_preview": {}, "create_work_item": false}),
        )
        .await;
    assert_eq!(forged, "approval_asked_for_elsewhere");
    for decision in ["APPROVE", "REJECT"] {
        let why = w
            .refused(
                "workflow.approval.decide",
                json!({"approval_id": approval, "decision": decision, "reason": null}),
            )
            .await;
        assert_eq!(why, "approval_decided_elsewhere");
    }
    let withdrawn = w.run("payroll.run.withdraw", at(&submitted)).await;
    assert_eq!(withdrawn["state"], "DRAFT");
    let posted = w.posted(run_id).await;
    assert_eq!(posted["state"], "POSTED");
    let kinds: Vec<&str> = posted["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "PREPARED",
            "SUBMITTED",
            "WITHDRAWN",
            "SUBMITTED",
            "APPROVED",
            "POSTED"
        ]
    );
    let journal = w
        .sql(&format!(
            "SELECT description, accounting_date::text AS on_date FROM book_journals WHERE id = '{}'",
            string(&posted["journal_id"])
        ))
        .await;
    assert_eq!(
        journal[0]["description"],
        format!("Payroll for {}", month_end().format("%B %Y"))
    );
    assert_eq!(journal[0]["on_date"], json!(month_end()));

    // Paid by hand, the month cannot be undone until the payment is.
    w.run(
        "payroll.salary.record_payment",
        json!({"bank_account_id": w.bank, "paid_on": today()}),
    )
    .await;
    let mut payload = at(&posted);
    payload["reason"] = json!("Wrong month");
    assert_eq!(
        w.refused("payroll.run.reverse", payload).await,
        "salary_already_paid"
    );
    w.finish().await;
}

/// Requirements 13.4, 14.1 and 14.6: a statement line that is the salaries is
/// not filed elsewhere, somebody without payroll cannot touch the run, and the
/// assistant is kept out even when it works for the owner.
#[tokio::test(flavor = "multi_thread")]
async fn salaries_are_out_of_reach_for_everybody_else() {
    let Some(w) = world().await else { return };
    let accepted = w
        .accepted(&register(&[
            [5_000_000, 0, 0, 0, 0, 0, 0, 0, 0],
            [3_000_000, 0, 0, 0, 0, 0, 0, 0, 0],
        ]))
        .await;
    w.posted(&accepted["run_id"]).await;
    let run = w
        .run(
            "payroll.pay_run.create",
            json!({"bank_account_id": w.bank, "pay_date": today(), "format": "PAIN_001_001_03"}),
        )
        .await;
    let manager = w.member("FINANCE_MANAGER").await;
    for (op, payload) in [
        ("payments.run.cancel", at(&run)),
        ("payments.run.export", at(&run)),
        ("payments.run.download", json!({"run_id": run["run_id"]})),
    ] {
        let key = format!("{op}-{}", w.next());
        let (status, _, bytes) = w.command_as(&manager, op, &key, payload).await;
        let body = String::from_utf8_lossy(&bytes).into_owned();
        assert_eq!(status, StatusCode::NOT_FOUND, "{op}: {}", body["error"]);
    }
    w.run("payments.run.export", at(&run)).await;
    for cents in [8_000_000, 3_000_000] {
        let line = w.line(cents, today(), "SALARY MARCH").await;
        let why = w
            .refused(
                "banking.line.categorize",
                json!({"bank_line_id": line, "book_id": w.book, "account_id": w.account("5801").await,
                       "party_id": null, "tax_code": null, "memo": "x"}),
            )
            .await;
        assert_eq!(why, "confirms_salary_payment", "{cents}");
    }
    w.run(
        "payroll.salary.record_payment",
        json!({"payment_run_id": run["run_id"], "paid_on": today()}),
    )
    .await;
    let journals = w
        .sql("SELECT COUNT(*) AS n FROM book_journals WHERE description = 'Salaries paid'")
        .await;
    assert_eq!(journals[0]["n"], 1, "one journal for everybody");

    let assistant = resolve_mcp(
        &w.registry,
        &core_lib::auth::TenantContext {
            user_id: w.owner.to_string(),
            tenant_id: w.tenant.to_string(),
            schema_name: schema_name(w.tenant),
            scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
        },
        &RequestSelection {
            entity_id: Some(w.entity),
            book_id: Some(w.book),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("mcp context");
    assert!(
        assistant.has_capability("payroll:read"),
        "it works as the owner"
    );
    assert!(!access::may_see(&assistant));
    let refused = pay::create_run(
        &w.registry,
        &assistant,
        "assistant-1",
        pay::PayRunSpec {
            bank_account_id: w.bank,
            pay_date: today(),
            format: Format::Pain001,
            employee_ids: None,
        },
    )
    .await
    .expect_err("the assistant is refused");
    assert_eq!(refused.reason(), "person_required");
    w.finish().await;
}

/// Property 18: for any payments to authorities and reversals of them, what is
/// outstanding is what is due less what was paid, never below zero; a payment
/// above it is refused; and each authority's account holds exactly what is
/// outstanding.
/// Validates: Requirements 8.1, 8.2
#[test]
fn property_18_an_authority_is_paid_what_it_is_due() {
    const OWED_TO: [(&str, &str); 4] = [
        ("PF", "2802"),
        ("ESI", "2803"),
        ("PT", "2804"),
        ("TDS", "2805"),
    ];
    let strategy = (
        proptest::collection::vec(cents(), 1..=3),
        proptest::collection::vec((0usize..4, 1i64..=12, any::<bool>()), 1..7),
    );
    property(strategy, |w, (pays, steps)| {
        Box::pin(async move {
            let accepted = w.accepted(&register(&pays)).await;
            let payroll = w.posted(&accepted["run_id"]).await;
            let due = |at: usize| -> i64 {
                pays.iter()
                    .map(|p| match at {
                        0 => p[2] + p[7],
                        1 => p[3] + p[8],
                        2 => p[4],
                        _ => p[5],
                    })
                    .sum()
            };
            let mut paid: Vec<(usize, Decimal, Value)> = Vec::new();
            for (at, tenths, undo) in steps {
                let already: Decimal = paid.iter().filter(|p| p.0 == at).map(|p| p.1).sum();
                let left = Decimal::new(due(at), 2) - already;
                let amount = (left * Decimal::new(tenths, 1)).round_dp(2);
                let payload = json!({"authority": OWED_TO[at].0, "month": this_month(),
                    "amount": core_lib::render::format_money(&amount), "paid_on": today(),
                    "bank_account_id": w.bank, "challan_reference": "C-1"});
                let op = "payroll.liability.record_payment";
                if amount.is_zero() {
                    assert_eq!(w.refused(op, payload).await, "amount_invalid");
                } else if amount > left {
                    assert_eq!(w.refused(op, payload).await, "amount_exceeds_outstanding");
                } else {
                    let made = w.run(op, payload).await;
                    paid.push((at, amount, made["payment_id"].clone()));
                }
                if undo {
                    if let Some((_, _, payment)) = paid.pop() {
                        reverse_liability(w, &payment).await;
                    }
                }
                let items = w.items("payroll/liabilities").await;
                let balances = w.balances().await;
                for (at, (authority, number)) in OWED_TO.iter().enumerate() {
                    let gone: Decimal = paid.iter().filter(|p| p.0 == at).map(|p| p.1).sum();
                    let expected = Decimal::new(due(at), 2) - gone;
                    let shown = items
                        .iter()
                        .find(|i| i["authority"] == *authority)
                        .map_or(Decimal::ZERO, |i| {
                            string(&i["outstanding"]).parse().unwrap()
                        });
                    assert_eq!(shown, expected, "{authority}");
                    assert_eq!(balances[*number], -expected, "{authority}");
                }
            }
            if !paid.is_empty() {
                let mut payload = at(&payroll);
                payload["reason"] = json!("Wrong month");
                let why = w.refused("payroll.run.reverse", payload).await;
                assert_eq!(why, "statutory_already_paid");
            }
            for (_, _, payment) in &paid {
                reverse_liability(w, payment).await;
            }
            w.reverse(&payroll).await;
            assert!(w.balances().await.values().all(|b| b.is_zero()));
        })
    });
}

async fn reverse_liability(w: &World, payment: &Value) {
    w.run(
        "payroll.liability.reverse_payment",
        json!({"payment_id": payment, "reversed_on": today(), "reason": "Wrong challan"}),
    )
    .await;
}

/// Requirements 1, 2.3, 3.4, 4 and 5.4: a month computed here, from figures a
/// person has reviewed to the payslip, and nothing posted that would come out
/// otherwise now.
#[tokio::test(flavor = "multi_thread")]
async fn a_month_computed_here_posts_as_it_was_approved() {
    if today() >= NaiveDate::from_ymd_opt(2027, 4, 1).unwrap() {
        // The bundled income-tax figures end with the tax year 2026-27.
        eprintln!("payroll_db: no bundled figures for this tax year, skipping");
        return;
    }
    let Some(w) = world().await else { return };
    let month = json!({"month": this_month()});
    assert_eq!(
        w.refused("payroll.run.prepare", month.clone()).await,
        "payroll_rules_not_reviewed"
    );
    let rules = w.read("payroll/rules").await;
    assert_eq!(
        rules["reviewed"],
        Value::Null,
        "off until a person has checked them"
    );
    assert_eq!(rules["approximate"], true);
    // Whoever manages other packs does not reach these.
    let other = w
        .refused(
            "extensions.packs.suspend",
            json!({"pack_id": "payroll.in-statutory.in", "pack_version": rules["version"],
                   "reason": "x"}),
        )
        .await;
    assert_eq!(other, "pack_belongs_to_payroll");
    w.run("payroll.rules.review", json!({"version": rules["version"]}))
        .await;
    assert_eq!(
        w.read("payroll/rules").await["reviewed"]["reviewed_by"],
        json!(format!("user:{}", w.owner))
    );

    for (code, kind, pf) in [
        ("BASIC", "EARNING", true),
        ("HRA", "EARNING", false),
        ("LOAN", "DEDUCTION", false),
    ] {
        let wage = kind == "EARNING";
        w.run(
            "payroll.component.upsert",
            json!({"code": code, "name": code, "kind": kind, "expected_revision": 0,
                   "pf_wage": pf, "esi_wage": wage, "pt_wage": wage, "taxable": wage,
                   "prorate": wage}),
        )
        .await;
    }
    let structure = w
        .run(
            "payroll.structure.revise",
            json!({"expected_revision": 0, "name": "Staff", "components": [
                {"code": "BASIC"}, {"code": "HRA", "percent_of": "BASIC", "rate": "0.40"}]}),
        )
        .await;
    for (at, employee) in w.employees.iter().enumerate() {
        w.run(
            "payroll.employee.revise",
            json!({"employee_id": employee, "expected_revision": 2, "effective_from": today(),
                   "joined_on": "2020-01-01", "work_state": "MH", "pf_member": at == 0,
                   "uan": "100123456789"}),
        )
        .await;
    }
    let assign = |employee: Uuid, revision: i32, basic: &str| {
        json!({"employee_id": employee, "expected_revision": revision,
               "effective_from": "2020-01-01", "structure_id": structure["structure_id"],
               "amounts": {"BASIC": basic}})
    };
    for employee in &w.employees[..2] {
        w.run(
            "payroll.assignment.revise",
            assign(*employee, 0, "50000.0000"),
        )
        .await;
    }

    // The third has no pay yet, which holds up the month.
    let run = w.run("payroll.run.prepare", month.clone()).await;
    assert_eq!(
        w.refused("payroll.run.submit", at(&run)).await,
        "run_has_problems"
    );
    assert_eq!(
        w.refused("payroll.run.prepare", month).await,
        "month_already_has_a_run"
    );
    w.run(
        "payroll.assignment.revise",
        assign(w.employees[2], 0, "50000.0000"),
    )
    .await;
    let mut again = at(&run);
    again["inputs"] = json!([{"employee_id": w.employees[1], "lop_days": "0",
                              "one_offs": {"LOAN": "1000.0000"}}]);
    let run = w.run("payroll.run.recompute", again).await;
    let shown = w.run_now(&run["run_id"]).await;
    let lines = shown["lines"].as_array().unwrap();
    // 50,000 and 40 per cent of it. PF is on 25,000; the loan is as given.
    assert_eq!(lines[0]["gross"], "70000.0000");
    assert_eq!(lines[0]["pf_employee"], "3000.0000");
    assert_eq!(lines[1]["pf_employee"], "0.0000");
    assert_eq!(lines[1]["other_deductions"], "1000.0000");

    // Approved, and then a pay changes: what was approved no longer comes out.
    let submitted = w.run("payroll.run.submit", at(&shown)).await;
    let mut decide = at(&submitted);
    decide["approve"] = json!(true);
    let approved = w.run("payroll.run.decide", decide).await;
    w.run(
        "payroll.assignment.revise",
        assign(w.employees[0], 1, "60000.0000"),
    )
    .await;
    assert_eq!(
        w.refused("payroll.run.post", at(&approved)).await,
        "run_basis_moved"
    );
    let draft = w.run("payroll.run.withdraw", at(&approved)).await;
    w.run("payroll.run.recompute", at(&draft)).await;
    let posted = w.posted(&run["run_id"]).await;
    assert_eq!(posted["lines"][0]["gross"], "84000.0000");
    assert_eq!(
        posted["lines"][1]["other_deductions"], "1000.0000",
        "inputs outlive a recomputation"
    );
    let slip = w
        .read(&format!(
            "payroll/payslip?run_id={}&employee_id={}",
            string(&run["run_id"]),
            w.employees[0]
        ))
        .await;
    assert_eq!(slip["draft"], false);
    assert_eq!(slip["gross"], "84000.0000");
    assert_eq!(slip["year_gross"], "84000.0000");

    // A correction afterwards goes the other way for one of them.
    let run = w
        .run(
            "payroll.run.adjust",
            json!({"month": this_month(), "lines": [
                {"employee_id": w.employees[0], "gross": "-4000.0000"}]}),
        )
        .await;
    let before = w.outstanding().await[0].0;
    w.posted(&run["run_id"]).await;
    let mut undo = at(&w.run_now(&posted["run_id"]).await);
    undo["reason"] = json!("Wrong");
    assert_eq!(
        w.refused("payroll.run.reverse", undo).await,
        "adjustment_posted_since"
    );
    let after = w.outstanding().await[0].0;
    assert_eq!(before - after, Decimal::new(4_000, 0));
    w.finish().await;
}
