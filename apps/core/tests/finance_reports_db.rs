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
use rust_decimal::Decimal;
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "finance-reports-test-secret";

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
            "SELECT p.start_date, p.end_date FROM fiscal_periods p \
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
        assert_eq!(lines.iter().map(|(_, v)| v).sum::<i64>(), 0);
        let (journal, event) = (Uuid::new_v4(), Uuid::new_v4());
        let seq = 1_000_000 + self.next();
        let mut script = format!(
            "INSERT INTO book_journals (id, book_id, entity_id, fiscal_period_id, head_seq, \
             accounting_date, description, source_event_id, command_id) \
             VALUES ('{journal}','{book}','{entity}', \
                     (SELECT id FROM fiscal_periods WHERE book_id = '{book}' \
                       ORDER BY (start_date <= '{day}' AND end_date >= '{day}') DESC, seq LIMIT 1), \
                     {seq},'{day}','Test','{event}','{}');",
            Uuid::new_v4()
        );
        for (ordinal, (key, whole)) in lines.iter().enumerate() {
            let (debit, credit) = ((*whole).max(0), (-whole).max(0));
            script.push_str(&format!(
                "INSERT INTO book_journal_lines (id, journal_id, book_id, ordinal, account_id, \
                 account_number, accounting_date, debit_amount, credit_amount, currency, \
                 functional_debit, functional_credit, functional_currency, source_event_id) \
                 SELECT '{}','{journal}','{book}',{ordinal},id,account_number,'{day}', \
                        {debit},{credit},'INR',{debit},{credit},'INR','{event}' \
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

    async fn try_run(&self, token: &str, op: &str, payload: Value) -> (StatusCode, Value) {
        let key = format!("{op}-{}", self.next());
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
        let (start, end) = (self.periods[0].0, self.periods[self.periods.len() - 1].1);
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
    let range = format!("start={}&end={}", w.periods[0].0, w.periods[0].1);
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
        "attachment; filename=\"profit-and-loss_{}_to_{}.csv\"",
        w.periods[0].0, w.periods[0].1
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
