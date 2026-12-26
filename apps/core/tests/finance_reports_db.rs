//! Database-backed proofs for the finance reports (spec
//! `.kiro/specs/suite-docs-email-reports/`, sections 9 to 11): the cash-flow
//! statement against real books, the report files, and budgets.
//!
//! Runs against ANY reachable Postgres, like `workspace_defaults_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test finance_reports_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use chrono::NaiveDate;
use core_lib::config::{DbTarget, Settings};
use core_lib::db::DbRegistry;
use core_lib::finance::identity::{self, OrganizationTarget, ProvisionCompanyRequest};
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

const SECRET: &str = "finance-reports-test-secret";
const CASES: u32 = 100;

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
    accounts: HashMap<&'static str, Uuid>,
    /// First and last day of each fiscal period of the first year, in order.
    periods: Vec<(NaiveDate, NaiveDate)>,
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

fn money(whole: i64) -> String {
    core_lib::render::format_money(&Decimal::new(whole, 0))
}

async fn world() -> Option<World> {
    let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
        eprintln!("finance_reports_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
        return None;
    };
    // Every test writes the same value, so a concurrent set cannot differ.
    std::env::set_var("JWT_SIGNING_SECRET", SECRET);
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
    let name = format!("lm_fr_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
        "finance-reports-company",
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
    let mut world = World {
        admin,
        name,
        router: core_lib::app_router_with(Some(registry.clone())),
        registry,
        seq: AtomicU32::new(1),
        tenant,
        entity: operation.result_entity_id.expect("entity"),
        book: Uuid::nil(),
        owner,
        token: token(owner, tenant),
        accounts: HashMap::new(),
        periods: Vec::new(),
    };
    world.book = id(&world
        .sql("SELECT primary_book_id FROM legal_entity_profile")
        .await[0]["primary_book_id"]);
    for (key, number, kind) in [
        ("bank", "1991", "ASSET"),
        ("customers", "1992", "ASSET"),
        ("machine", "1993", "ASSET"),
        ("worn", "1994", "ASSET"),
        ("loan", "2991", "LIABILITY"),
        ("owner", "3991", "EQUITY"),
        ("sales", "4991", "REVENUE"),
        ("rent", "6991", "EXPENSE"),
        ("wear", "6992", "EXPENSE"),
    ] {
        let account = Uuid::new_v4();
        world
            .exec(&format!(
                "INSERT INTO chart_of_accounts \
                 (id, account_number, account_name, account_type, current_balance, is_active) \
                 VALUES ('{account}','{number}','Test {key}','{kind}',0,true)"
            ))
            .await;
        world.accounts.insert(key, account);
    }
    let (entity, bank, command) = (world.entity, world.accounts["bank"], Uuid::new_v4());
    world
        .exec(&format!(
            "INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, display_name, \
             currency, external_ref_masked, connector, posting_role, ledger_account_id, status, \
             opened_command_id, opened_by_kind, opened_by_id) \
             VALUES ('{}','{entity}','bank','Test bank','INR','xxxx','MANUAL','LEDGER', \
             '{bank}','ACTIVE','{command}','USER','{owner}')",
            Uuid::new_v4()
        ))
        .await;
    world.periods = world
        .sql(&format!(
            "SELECT p.start_date, p.end_date - 1 AS end_date FROM fiscal_periods p \
             JOIN fiscal_years y ON y.id = p.fiscal_year_id \
             WHERE p.book_id = '{}' AND y.start_date = \
                   (SELECT MIN(start_date) FROM fiscal_years WHERE book_id = '{}') \
             ORDER BY p.seq",
            world.book, world.book
        ))
        .await
        .iter()
        .map(|p| {
            let day = |key: &str| p[key].as_str().unwrap().parse().unwrap();
            (day("start_date"), day("end_date"))
        })
        .collect();
    assert!(world.periods.len() >= 3, "{:?}", world.periods);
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

    /// A posted journal in whole rupees, debit positive: on `day`, in `book`.
    async fn journal(&self, entity: Uuid, book: Uuid, day: NaiveDate, lines: &[(&str, i64)]) {
        self.entered(entity, book, day, 0, 1, lines).await;
    }

    /// A journal entered `days_ago`, each unit of its own currency worth `rate`
    /// rupees (dollars when that is not one).
    async fn entered(
        &self,
        entity: Uuid,
        book: Uuid,
        day: NaiveDate,
        days_ago: i64,
        rate: i64,
        lines: &[(&str, i64)],
    ) {
        let currency = if rate == 1 { "INR" } else { "USD" };
        assert_eq!(lines.iter().map(|(_, v)| v).sum::<i64>(), 0);
        let (journal, event) = (Uuid::new_v4(), Uuid::new_v4());
        let seq = 1_000_000 + self.next();
        let mut script = format!(
            "INSERT INTO book_journals (id, book_id, entity_id, fiscal_period_id, head_seq, \
             accounting_date, description, source_event_id, command_id) \
             VALUES ('{journal}','{book}','{entity}', \
                     (SELECT id FROM fiscal_periods WHERE book_id = '{book}' \
                       ORDER BY (start_date <= '{day}' AND end_date > '{day}') DESC, seq LIMIT 1), \
                     {seq},'{day}','Test','{event}','{}');",
            Uuid::new_v4()
        );
        for (ordinal, (key, whole)) in lines.iter().enumerate() {
            let (debit, credit) = ((*whole).max(0), (-whole).max(0));
            script.push_str(&format!(
                "INSERT INTO book_journal_lines (id, journal_id, book_id, ordinal, account_id, \
                 account_number, accounting_date, debit_amount, credit_amount, currency, \
                 functional_debit, functional_credit, functional_currency, source_event_id, \
                 posted_at) \
                 SELECT '{}','{journal}','{book}',{ordinal},id,account_number,'{day}', \
                        {debit},{credit},'{currency}',{debit}*{rate},{credit}*{rate},'INR', \
                        '{event}',NOW() - INTERVAL '{days_ago} days' \
                   FROM chart_of_accounts WHERE id = '{}';",
                Uuid::new_v4(),
                self.accounts[key]
            ));
        }
        self.exec(&script).await;
    }

    async fn send(
        &self,
        token: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/v2/finance/{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("x-entity-id", self.entity.to_string())
            .header("x-book-id", self.book.to_string())
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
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

    async fn read(&self, path: &str) -> Value {
        let (status, _, bytes) = self
            .send(&self.token, "GET", &format!("reads/reporting/{path}"), None)
            .await;
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    /// The answer of a read that takes a body.
    async fn ask(&self, name: &str, body: Value) -> (StatusCode, Value) {
        let path = format!("reads/reporting/{name}");
        let (status, _, bytes) = self.send(&self.token, "POST", &path, Some(body)).await;
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    /// The first year's id.
    async fn year(&self) -> Uuid {
        id(&self
            .sql(&format!(
                "SELECT id FROM fiscal_years WHERE book_id = '{}' ORDER BY start_date LIMIT 1",
                self.book
            ))
            .await[0]["id"])
    }

    /// A budget line of whole rupees in the first period and nothing after.
    fn line(&self, key: &str, first: i64) -> Value {
        let mut amounts = vec!["0".to_string(); self.periods.len()];
        amounts[0] = first.to_string();
        json!({"account_id": self.accounts[key], "amounts": amounts})
    }

    async fn try_run(&self, token: &str, op: &str, payload: Value) -> (StatusCode, Value) {
        let key = format!("{op}-{}", self.next());
        self.run_as(token, op, &key, payload).await
    }

    async fn run_as(
        &self,
        token: &str,
        op: &str,
        key: &str,
        payload: Value,
    ) -> (StatusCode, Value) {
        let body = json!({"idempotency_key": key, "payload": payload});
        let (status, _, bytes) = self
            .send(token, "POST", &format!("commands/{op}"), Some(body))
            .await;
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    /// The result of a command that must succeed.
    async fn run(&self, op: &str, payload: Value) -> Value {
        let (status, body) = self.try_run(&self.token, op, payload).await;
        assert_eq!(status, StatusCode::OK, "{op}: {body}");
        assert_eq!(body["state"], "SUCCEEDED", "{op}: {body}");
        body["receipt"]["result"].clone()
    }

    /// The reason a command that must be refused gives.
    async fn refused(&self, op: &str, payload: Value) -> String {
        let (status, body) = self.try_run(&self.token, op, payload).await;
        assert!(!status.is_success(), "{op}: {status} {body}");
        body["error"]["reason"]
            .as_str()
            .unwrap_or_else(|| panic!("{op}: {body}"))
            .to_string()
    }

    /// Someone on the workspace with `role`.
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
                 VALUES ('{user}','{user}@reports.test','!external-auth','',''); \
                 INSERT INTO global_catalog.entity_memberships \
                 (entity_id,user_id,role,granted_scopes) \
                 VALUES ('{}','{user}','{role}',ARRAY[{scopes}]::text[])",
                self.entity
            ))
            .await
            .expect("member");
        token(user, self.tenant)
    }

    /// Another company in the same schema, with a primary book of its own.
    async fn other_company(&self) -> (Uuid, Uuid) {
        let (entity, book, year) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let last = self.periods[self.periods.len() - 1].1;
        let (start, end) = (self.periods[0].0, last.succ_opt().unwrap());
        self.exec(&format!(
            "INSERT INTO legal_entity_profile \
             (entity_id, display_name, legal_name, functional_currency) \
             VALUES ('{entity}','Birch','Birch','INR'); \
             INSERT INTO books (id, entity_id, code, name, kind, lifecycle, currency) \
             VALUES ('{book}','{entity}','B2','Birch books','PRIMARY','ACTIVE','INR'); \
             INSERT INTO fiscal_years (id, book_id, code, start_date, end_date) \
             VALUES ('{year}','{book}','FY','{start}','{end}'); \
             INSERT INTO fiscal_periods \
             (id, fiscal_year_id, book_id, seq, name, start_date, end_date) \
             VALUES ('{}','{year}','{book}',1,'P1','{start}','{end}');",
            Uuid::new_v4()
        ))
        .await;
        (entity, book)
    }
}

/// Requirements 9.1 to 9.4: the statement reads the caller's own company, an
/// account moves when a person says so, and the choice is kept as history.
#[tokio::test(flavor = "multi_thread")]
async fn the_cash_flow_statement_reads_its_own_company_and_follows_the_classes() {
    let Some(w) = world().await else { return };
    let (before, during) = (w.periods[0].0, w.periods[1].0);
    let post = |day, lines: &'static [(&'static str, i64)]| w.journal(w.entity, w.book, day, lines);
    post(before, &[("bank", 5_000), ("owner", -5_000)]).await;
    post(during, &[("customers", 1_000), ("sales", -1_000)]).await;
    post(during, &[("bank", 700), ("customers", -700)]).await;
    post(during, &[("rent", 200), ("bank", -200)]).await;
    post(during, &[("machine", 1_500), ("bank", -1_500)]).await;
    post(during, &[("wear", 100), ("worn", -100)]).await;
    post(during, &[("bank", 2_000), ("loan", -2_000)]).await;
    // After the period, and in somebody else's books: neither is read.
    post(w.periods[2].0, &[("bank", 9), ("sales", -9)]).await;
    let (other, other_book) = w.other_company().await;
    w.journal(other, other_book, during, &[("bank", 77), ("sales", -77)])
        .await;

    let path = format!("cash_flow?start={}&end={}", w.periods[1].0, w.periods[1].1);
    let flow = w.read(&path).await;
    assert_eq!(flow["currency"], "INR");
    assert_eq!(flow["net_profit"], money(700));
    // 700 earned, 300 still owed, 100 of wear, 2,000 borrowed; and the machine,
    // which nothing marks as a fixed asset yet.
    assert_eq!(flow["operating"]["total"], money(1_000));
    assert_eq!(flow["investing"]["total"], money(0));
    assert_eq!(flow["net_change"], money(1_000));
    assert_eq!(flow["cash_at_start"], money(5_000));
    assert_eq!(flow["cash_at_end"], money(6_000));
    assert_eq!(flow["reconciles"], true);
    assert_eq!(flow["cash_accounts"].as_array().unwrap().len(), 1);
    assert_eq!(flow["defaulted_accounts"].as_array().unwrap().len(), 5);

    let op = "reporting.cash_flow.classify";
    let put = |key: &str, class: &str| json!({"account_id": w.accounts[key], "cash_class": class});
    w.run(op, put("machine", "FINANCING")).await;
    w.run(op, put("machine", "INVESTING")).await;
    w.run(op, put("loan", "FINANCING")).await;
    let flow = w.read(&path).await;
    assert_eq!(flow["operating"]["total"], money(500));
    assert_eq!(flow["investing"]["total"], money(-1_500));
    assert_eq!(flow["financing"]["total"], money(2_000));
    assert_eq!(flow["net_change"], money(1_000));
    assert_eq!(flow["investing"]["lines"][0]["source"], "CHOSEN");
    assert_eq!(flow["defaulted_accounts"].as_array().unwrap().len(), 3);
    let classes = w.read("list_cash_classes").await["items"].clone();
    let class_of = |key: &str| {
        let wanted = json!(w.accounts[key]);
        let found = classes.as_array().unwrap().iter();
        let found = found.clone().find(|c| c["account_id"] == wanted);
        found.map(|c| (c["cash_class"].clone(), c["source"].clone()))
    };
    assert_eq!(
        class_of("bank"),
        Some((json!("CASH"), json!("BANK_ACCOUNT")))
    );
    assert_eq!(
        class_of("machine"),
        Some((json!("INVESTING"), json!("CHOSEN")))
    );
    assert_eq!(class_of("sales"), None);
    assert_eq!(
        w.sql("SELECT cash_class FROM cash_flow_account_classes ORDER BY seq")
            .await
            .len(),
        3
    );

    assert_eq!(
        w.refused(op, put("sales", "OPERATING")).await,
        "not_a_balance_sheet_account"
    );
    let viewer = w.member("DATA_ENTRY").await;
    let (status, body) = w.try_run(&viewer, op, put("loan", "OPERATING")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let backwards = format!("reads/reporting/cash_flow?start={}&end={before}", during);
    let (status, _, _) = w.send(&w.token, "GET", &backwards, None).await;
    assert!(status.is_client_error(), "{status}");
    w.finish().await;
}

/// Requirements 10.1 to 10.4: a file says what the read says, in full, and only
/// to someone who may export.
#[tokio::test(flavor = "multi_thread")]
async fn report_files_say_what_the_reads_say() {
    let Some(w) = world().await else { return };
    let day = w.periods[0].0;
    // To the end of today: statements go by when an entry was posted, or by its
    // own date, and this one was posted just now with an earlier date.
    let end = chrono::Utc::now().date_naive().succ_opt().unwrap();
    let range = format!("start={}&end={end}", w.periods[0].0);
    let export = |rest: String| {
        let w = &w;
        async move {
            let path = format!("reads/reporting/export?{rest}");
            w.send(&w.token, "GET", &path, None).await
        }
    };
    let reason = |bytes: &[u8]| {
        let body: Value = serde_json::from_slice(bytes).unwrap();
        body["error"]["reason"].as_str().unwrap().to_string()
    };
    let income = format!("report=income_statement&{range}");
    w.journal(w.entity, w.book, day, &[("bank", 1_200), ("sales", -1_200)])
        .await;

    let (status, headers, csv) = export(format!("{income}&format=csv")).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&csv));
    assert_eq!(headers["content-type"], "text/csv; charset=utf-8");
    assert_eq!(headers["cache-control"], "no-store");
    let name = format!(
        "attachment; filename=\"profit-and-loss_{}_to_{end}.csv\"",
        w.periods[0].0
    );
    assert_eq!(headers["content-disposition"].to_str().unwrap(), name);
    let csv = String::from_utf8(csv).unwrap();
    assert!(csv.starts_with("\u{feff}\"Account\",\"Name\",\"Amount\"\r\n"));
    assert!(
        csv.contains("\"4991\",\"Test sales\",\"1200.0000\"\r\n"),
        "{csv}"
    );
    assert!(
        csv.ends_with("\"\",\"Net income\",\"1200.0000\"\r\n"),
        "{csv}"
    );
    let read = w.read(&format!("income_statement?{range}")).await;
    let accounts = |section: &str| read[section]["rows"].as_array().unwrap().len();
    // The headings, two for each section, and the net income.
    let lines = accounts("revenue") + accounts("expenses") + 6;
    assert_eq!(csv.lines().count(), lines);

    for (report, scope) in [
        ("income_statement", range.clone()),
        ("trial_balance", range.clone()),
        ("cash_flow", range.clone()),
        ("balance_sheet", format!("as_of={day}")),
    ] {
        let (status, headers, pdf) = export(format!("report={report}&{scope}&format=pdf")).await;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(headers["content-type"], "application/pdf");
        assert!(pdf.starts_with(b"%PDF-"), "{report}");
    }

    for (rest, expected) in [
        (
            format!("report=ar_aging&as_of={day}&format=csv"),
            "nothing_to_export",
        ),
        (
            format!(
                "report=customer_statement&{range}&party_id={}&format=pdf",
                Uuid::new_v4()
            ),
            "nothing_to_export",
        ),
        (format!("{income}&format=xlsx"), "unknown_variant"),
        (
            format!("report=anything&{range}&format=csv"),
            "unknown_variant",
        ),
        ("report=income_statement&format=csv".into(), "required"),
    ] {
        let (status, _, bytes) = export(rest.clone()).await;
        assert!(status.is_client_error(), "{rest}: {status}");
        let reason = reason(&bytes);
        assert!(reason.contains(expected), "{rest}: {reason}");
    }
    // Without `ledger:read` a membership holds no right to export.
    let clerk = w.member("DATA_ENTRY").await;
    w.registry
        .catalog
        .execute_unprepared(
            "UPDATE global_catalog.entity_memberships \
                SET granted_scopes = ARRAY['ledger:write']::text[] WHERE role = 'DATA_ENTRY'",
        )
        .await
        .unwrap();
    let path = format!("reads/reporting/export?{income}&format=csv");
    let (status, _, _) = w.send(&clerk, "GET", &path, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // A file never leaves rows out: past the most it holds, it is refused.
    w.exec(
        "INSERT INTO chart_of_accounts \
         (id, account_number, account_name, account_type, current_balance, is_active) \
         SELECT uuid_generate_v4(), 'X' || n, 'Extra ' || n, 'ASSET', 0, true \
           FROM generate_series(1, 10001) n",
    )
    .await;
    let (status, _, bytes) = export(format!("report=trial_balance&{range}&format=csv")).await;
    assert!(status.is_client_error(), "{status}");
    assert_eq!(reason(&bytes), "export_too_large:max:10000");
    w.finish().await;
}

// ---------------------------------------------------------------------------
// budgets
// ---------------------------------------------------------------------------

const CREATE: &str = "reporting.budget.create";
const REVISE: &str = "reporting.budget.revise";
const SET_STATUS: &str = "reporting.budget.set_status";

/// Requirements 11.1 to 11.4: a budget from prefill to comparison, and what it
/// refuses.
#[tokio::test(flavor = "multi_thread")]
async fn a_budget_is_planned_put_in_force_and_compared_with_the_books() {
    let Some(w) = world().await else { return };
    let year = w.year().await;
    let day = w.periods[0].0;
    w.journal(w.entity, w.book, day, &[("bank", 875), ("sales", -875)])
        .await;
    w.journal(w.entity, w.book, day, &[("rent", 300), ("bank", -300)])
        .await;
    w.journal(w.entity, w.book, day, &[("wear", 40), ("worn", -40)])
        .await;
    // The first day of the next period is not in this one.
    w.journal(
        w.entity,
        w.book,
        w.periods[1].0,
        &[("rent", 1), ("bank", -1)],
    )
    .await;
    // Another company's spending is in the same tables and must not be read.
    let (other, other_book) = w.other_company().await;
    w.journal(other, other_book, day, &[("rent", 9), ("bank", -9)])
        .await;

    let plan = |lines: Value| json!({"name": "Plan", "fiscal_year_id": year, "lines": lines});
    let lines = json!([w.line("sales", 1_000), w.line("rent", 300)]);
    let (status, body) = w
        .ask(
            "preview_budget",
            json!({"fiscal_year_id": year, "lines": lines}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["totals"]["net"]["total"], money(700));
    assert_eq!(w.count_budgets().await, 0);

    let first = w
        .run_as(&w.token, CREATE, "one-key", plan(lines.clone()))
        .await;
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);
    let again = w
        .run_as(&w.token, CREATE, "one-key", plan(lines.clone()))
        .await;
    let made = first.1["receipt"]["result"].clone();
    assert_eq!(again.1["receipt"]["result"], made);
    assert_eq!(w.count_budgets().await, 1);
    assert_eq!(made["status"], "DRAFT");
    assert_eq!(made["revision"], 1);
    assert_eq!(made["net_total"], money(700));
    let budget = made["budget_id"].as_str().unwrap().to_string();

    let path = format!("budget_vs_actual?budget_id={budget}&from_period=1&to_period=1");
    let compared = w.read(&path).await;
    assert_eq!(compared["start"], json!(w.periods[0].0));
    assert_eq!(compared["end"], json!(w.periods[0].1));
    let cell = |key: &str| {
        let wanted = json!(w.accounts[key]);
        let accounts = compared["accounts"].as_array().unwrap();
        let found = accounts.iter().find(|a| a["account_id"] == wanted);
        found.map(|a| a["total"].clone())
    };
    let expect = |budget, actual, variance, percent: Option<&str>, outcome: &str| {
        Some(
            json!({"budget": money(budget), "actual": money(actual), "variance": money(variance),
                    "variance_percent": percent, "outcome": outcome}),
        )
    };
    assert_eq!(
        cell("sales"),
        expect(1_000, 875, -125, Some("-12.50"), "UNFAVOURABLE")
    );
    assert_eq!(cell("rent"), expect(300, 300, 0, Some("0.00"), "ON_BUDGET"));
    // Nobody planned for it, so it has no percentage, but it is there.
    assert_eq!(cell("wear"), expect(0, 40, 40, None, "UNFAVOURABLE"));
    assert_eq!(cell("bank"), None);
    let net = compared["totals"]["net"]["total"].clone();
    assert_eq!(
        Some(net),
        expect(700, 535, -165, Some("-23.57"), "UNFAVOURABLE")
    );
    let export = format!(
        "reads/reporting/export?report=budget_vs_actual&format=csv&budget_id={budget}&to_period=1"
    );
    let (status, headers, csv) = w.send(&w.token, "GET", &export, None).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&csv));
    assert!(headers["content-disposition"]
        .to_str()
        .unwrap()
        .contains("budget-against-actual_plan-revision-1_"));
    assert!(String::from_utf8(csv).unwrap().contains(
        "\"\",\"Net income\",\"700.0000\",\"535.0000\",\"-165.0000\",\"-23.57\",\"Unfavourable\""
    ));

    // What a budget cannot hold.
    let extra = |first: Value| json!([first, w.line("rent", 1)]);
    let mut short = w.line("sales", 1);
    short["amounts"].as_array_mut().unwrap().pop();
    let mut fine = w.line("sales", 1);
    fine["amounts"][0] = json!("1.00001");
    let many: Vec<Value> = (0..101)
        .map(|_| json!({"account_id": Uuid::new_v4(), "amounts": []}))
        .collect();
    for (lines, expected) in [
        (json!([]), "budget_needs_a_line"),
        (
            extra(w.line("bank", 1)),
            "budget_account_not_income_or_expense",
        ),
        (extra(w.line("rent", 1)), "budget_account_twice"),
        (extra(short), "budget_needs_one_amount_per_period"),
        (json!(many), "budget_too_many_accounts:max:100"),
    ] {
        let mut payload = plan(lines);
        payload["name"] = json!("Another");
        let reason = w.refused(CREATE, payload).await;
        assert!(reason.contains(expected), "{expected}: {reason}");
    }
    let (status, _) = w.try_run(&w.token, CREATE, plan(extra(fine))).await;
    assert!(status.is_client_error());
    let mut twin = plan(lines.clone());
    twin["name"] = json!(" PLAN ");
    assert_eq!(w.refused(CREATE, twin).await, "budget_name_taken");
    let clerk = w.member("DATA_ENTRY").await;
    let (status, _) = w.try_run(&clerk, CREATE, plan(lines.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Another company's budget is not found, by any read or command.
    let foreign = Uuid::new_v4();
    w.exec(&format!(
        "INSERT INTO gl_budgets (budget_id, entity_id, book_id, fiscal_year_id, name, \
         created_command_id, created_by_kind, created_by_id) \
         SELECT '{foreign}','{other}','{other_book}',id,'Theirs','{foreign}','USER','{0}' \
           FROM fiscal_years WHERE book_id = '{other_book}'; \
         INSERT INTO gl_budget_revisions (budget_id, revision, lines_digest, \
         created_command_id, created_by_kind, created_by_id) \
         VALUES ('{foreign}',1,repeat('a',64),'{foreign}','USER','{0}'); \
         INSERT INTO gl_budget_status_events (budget_id, status, command_id, set_by_kind, set_by_id) \
         VALUES ('{foreign}','DRAFT','{foreign}','USER','{0}');",
        w.owner
    ))
    .await;
    for read in ["get_budget", "budget_vs_actual"] {
        let path = format!("reads/reporting/{read}?budget_id={foreign}");
        let (status, _, _) = w.send(&w.token, "GET", &path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{read}");
    }
    let take = json!({"budget_id": foreign, "expected_revision": 1, "status": "ACTIVE"});
    let (status, _) = w.try_run(&w.token, SET_STATUS, take).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let listed = w.read("list_budgets").await["items"].clone();
    assert_eq!(listed.as_array().unwrap().len(), 1);

    // The first year has nothing before it; the next is drafted from it.
    let (status, _, bytes) = w
        .send(
            &w.token,
            "GET",
            &format!("reads/reporting/budget_prefill?fiscal_year_id={year}"),
            None,
        )
        .await;
    assert!(status.is_client_error());
    assert!(String::from_utf8_lossy(&bytes).contains("no_prior_fiscal_year"));
    let next = w.periods[w.periods.len() - 1].1.succ_opt().unwrap();
    w.run(
        "close.fiscal_year.open",
        json!({"expected_start_date": next}),
    )
    .await;
    let next_year = id(&w
        .sql(&format!(
            "SELECT id FROM fiscal_years WHERE book_id = '{}' AND start_date = '{next}'",
            w.book
        ))
        .await[0]["id"]);
    let draft = w
        .read(&format!(
            "budget_prefill?fiscal_year_id={next_year}&uplift=10"
        ))
        .await;
    assert_eq!(draft["lines"].as_array().unwrap().len(), 3);
    assert_eq!(
        draft["totals"]["revenue"]["amounts"][0], "962.5000",
        "{draft}"
    );
    assert_eq!(draft["totals"]["net"]["amounts"][0], "588.5000");
    assert_eq!(draft["totals"]["net"]["amounts"][1], "-1.1000");

    // A file comes back classified, and what is good can be saved as it is.
    let heads: Vec<String> = w
        .periods
        .iter()
        .map(|(start, _)| start.format("%b %Y").to_string())
        .collect();
    let zeros = vec!["5"; heads.len()].join(",");
    let csv = format!(
        "Account number,{}\r\n4991,{zeros}\r\n1991,{zeros}\r\n",
        heads.join(",")
    );
    let (_, body) = w
        .ask(
            "preview_budget_import",
            json!({"fiscal_year_id": year, "csv": csv}),
        )
        .await;
    let preview = &body["data"];
    assert_eq!(preview["counts"], json!({"add": 1, "invalid": 1}), "{body}");
    let mut imported = plan(preview["lines"].clone());
    imported["name"] = json!("From a file");
    let imported = w.run(CREATE, imported).await;
    assert_eq!(imported["revenue_total"], money(5 * w.periods.len() as i64));
    assert_eq!(imported["expense_total"], money(0));
    w.finish().await;
}

impl World {
    async fn count_budgets(&self) -> usize {
        self.sql("SELECT budget_id FROM gl_budgets").await.len()
    }

    /// `(amount of the first period, digest)` of a revision as it reads now.
    async fn revision(&self, budget: &str, revision: usize) -> (Value, Value) {
        let read = self
            .read(&format!(
                "get_budget?budget_id={budget}&revision={revision}"
            ))
            .await;
        assert_eq!(read["revision"], json!(revision));
        let digest = read["revisions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["revision"] == json!(revision))
            .unwrap()["lines_digest"]
            .clone();
        (read["lines"][0]["amounts"][0].clone(), digest)
    }
}

#[derive(Debug, Clone)]
enum Step {
    /// Revise, having seen a revision this far from the latest.
    Revise(i64, i64),
    Status(&'static str),
}

/// Property 21: for any run of revisions and status changes, stale ones
/// included, every earlier revision reads back with the same lines and digest, a
/// stale revision is refused and changes nothing, and the status only moves from
/// draft to active to retired.
///
/// Validates: Requirements 11.2
#[test]
fn property_21_a_budgets_history_never_changes() {
    let step = prop_oneof![
        3 => (prop_oneof![3 => Just(0i64), 1 => Just(-1), 1 => Just(1)], 1i64..1_000_000)
            .prop_map(|(off, amount)| Step::Revise(off, amount)),
        2 => prop::sample::select(vec!["ACTIVE", "RETIRED"]).prop_map(Step::Status),
    ];
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let Some(w) = runtime.block_on(world()) else {
        return;
    };
    let year = runtime.block_on(w.year());
    let mut runner = TestRunner::new(Config {
        cases: CASES,
        failure_persistence: None,
        ..Config::default()
    });
    let result = runner.run(&prop::collection::vec(step, 1..7), |steps| {
        runtime.block_on(async {
            let name = format!("Budget {}", w.next());
            let made = w
                .run(
                    CREATE,
                    json!({"name": name, "fiscal_year_id": year, "lines": [w.line("rent", 7)]}),
                )
                .await;
            let budget = made["budget_id"].as_str().unwrap().to_string();
            let mut history = vec![w.revision(&budget, 1).await];
            assert_eq!(history[0].0, money(7));
            let mut status = "DRAFT";
            for step in steps {
                let latest = history.len() as i64;
                match step {
                    Step::Revise(off, amount) => {
                        let payload = json!({"budget_id": budget, "expected_revision": latest + off,
                                             "lines": [w.line("rent", amount)]});
                        let (code, body) = w.try_run(&w.token, REVISE, payload).await;
                        if off != 0 {
                            assert_eq!(code, StatusCode::CONFLICT, "{body}");
                        } else if status == "RETIRED" {
                            assert_eq!(body["error"]["reason"], "budget_retired");
                        } else {
                            assert_eq!(code, StatusCode::OK, "{body}");
                            history.push(w.revision(&budget, history.len() + 1).await);
                            assert_eq!(history[history.len() - 1].0, money(amount));
                        }
                    }
                    Step::Status(to) => {
                        let payload = json!({"budget_id": budget, "expected_revision": latest,
                                             "status": to});
                        let (code, body) = w.try_run(&w.token, SET_STATUS, payload).await;
                        if (status, to) == ("DRAFT", "ACTIVE")
                            || (status, to) == ("ACTIVE", "RETIRED")
                        {
                            assert_eq!(code, StatusCode::OK, "{body}");
                            status = to;
                        } else {
                            assert_eq!(body["error"]["reason"], format!("budget_is:{status}"));
                        }
                    }
                }
                let now = w.read(&format!("get_budget?budget_id={budget}")).await;
                assert_eq!(now["status"], status);
                assert_eq!(now["latest_revision"], json!(history.len()));
            }
            for (at, seen) in history.iter().enumerate() {
                assert_eq!(&w.revision(&budget, at + 1).await, seen);
            }
        });
        Ok(())
    });
    runtime.block_on(w.finish());
    result.unwrap_or_else(|e| panic!("{e}"));
}

/// Property 15: for any balanced journals, with accounting dates and posting
/// times in any order and any transaction currencies, the income statement for a
/// range is the functional movement of the lines dated in it, whenever they were
/// posted, and the balances beside it are functional too.
///
/// Validates: Requirements 8.1
#[test]
fn property_15_statements_go_by_accounting_date_and_functional_amounts() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let Some(w) = runtime.block_on(world()) else {
        return;
    };
    let days = (w.periods[2].1 - w.periods[0].0).num_days();
    let journal = (
        0..=days,
        0i64..2_000,
        prop::sample::select(vec![1i64, 83, 90]),
        prop::sample::select(vec![("bank", "sales"), ("rent", "bank"), ("sales", "bank")]),
        1i64..100_000,
    );
    let mut runner = TestRunner::new(Config {
        cases: CASES,
        failure_persistence: None,
        ..Config::default()
    });
    let strategy = (prop::collection::vec(journal, 1..5), 0..=days, 0..=days);
    // The books only grow, so every case is also checked against all before it.
    let posted = std::sync::Mutex::new(Vec::<(NaiveDate, &'static str, i64)>::new());
    let result = runner.run(&strategy, |(journals, one, other)| {
        runtime.block_on(async {
            let on = |offset: i64| w.periods[0].0 + chrono::Duration::days(offset);
            for (offset, days_ago, rate, (debit, credit), amount) in journals {
                let lines = [(debit, amount), (credit, -amount)];
                w.entered(w.entity, w.book, on(offset), days_ago, rate, &lines)
                    .await;
                let mut posted = posted.lock().unwrap();
                posted.push((on(offset), debit, amount * rate));
                posted.push((on(offset), credit, -amount * rate));
            }
            let (from, to) = (on(one.min(other)), on(one.max(other)));
            let moved = |key: &str, from: NaiveDate, to: NaiveDate| -> i64 {
                let posted = posted.lock().unwrap();
                let lines = posted
                    .iter()
                    .filter(|(d, k, _)| *k == key && (from..=to).contains(d));
                lines.map(|(_, _, v)| v).sum()
            };
            let shown = |section: &Value, number: &str| {
                let rows = section["rows"].as_array().unwrap();
                let row = rows.iter().find(|r| r["account_number"] == number);
                row.map(|r| r["net_balance"].clone())
            };
            let income = w
                .read(&format!("income_statement?start={from}&end={to}"))
                .await;
            assert_eq!(
                shown(&income["revenue"], "4991"),
                Some(json!(money(-moved("sales", from, to))))
            );
            assert_eq!(
                shown(&income["expenses"], "6991"),
                Some(json!(money(moved("rent", from, to))))
            );
            // As at a day, and as it stands now.
            let at = w.read(&format!("balance_sheet?as_of={to}")).await;
            let bank = moved("bank", NaiveDate::MIN, to);
            assert_eq!(shown(&at["assets"], "1991"), Some(json!(money(bank))));
            assert_eq!(at["balanced"], true);
            let now = w.read("balance_sheet").await;
            let bank = json!(money(moved("bank", NaiveDate::MIN, NaiveDate::MAX)));
            assert_eq!(shown(&now["assets"], "1991"), Some(bank.clone()));
            let accounts = w
                .sql(&format!(
                    "SELECT {} AS balance FROM chart_of_accounts a WHERE account_number = '1991'",
                    core_lib::accounting::canonical::balance_expr(w.book, "a")
                ))
                .await;
            let balance: Decimal = accounts[0]["balance"].to_string().parse().unwrap();
            assert_eq!(json!(core_lib::render::format_money(&balance)), bank);
        });
        Ok(())
    });
    runtime.block_on(w.finish());
    result.unwrap_or_else(|e| panic!("{e}"));
}
