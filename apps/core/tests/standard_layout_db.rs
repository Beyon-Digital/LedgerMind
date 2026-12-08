//! Database-backed proofs for the standard layout server work (spec
//! `.kiro/specs/standard-layout/`, B1-B9): the new reads and the two one-step
//! commands, driven through the real HTTP router.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test standard_layout_db
//! ```
//!
//! With the host unset every database test prints a notice and passes.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{Datelike, Days, NaiveDate};
use core_lib::auth::TenantContext;
use core_lib::config::{DbTarget, Settings};
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::{authority, uow::Execution};
use core_lib::finance::commercial::documents as docs;
use core_lib::finance::context::{self, AccountingDate};
use core_lib::finance::copilot::reach::{decision_for, registry, Decision, Review};
use core_lib::finance::reconciliation::engine::{MatchRule, TolerancePolicy};
use core_lib::finance::reconciliation::service as recon;
use core_lib::finance::settlements;
use core_lib::finance::{identity, quick_entry};
use core_lib::workspaces::OWNER_SCOPES;
use http_body_util::BodyExt;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use rust_decimal::Decimal;
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
use sea_orm_migration::MigratorTrait;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "standard-layout-test-secret";
const CASES: u32 = 100;

// ---------------------------------------------------------------------------
// harness
// ---------------------------------------------------------------------------

struct World {
    admin: DatabaseConnection,
    name: String,
    registry: Arc<DbRegistry>,
    conn: DatabaseConnection,
    router: axum::Router,
    schema: String,
    entity: Uuid,
    book: Uuid,
    ctx: ResolvedExecutionContext,
    token: String,
    clerk_token: String,
    accounts: HashMap<&'static str, Uuid>,
    customer: Uuid,
    vendor: Uuid,
    bank_a: Uuid,
    bank_b: Uuid,
    imports: HashMap<Uuid, Uuid>,
    seq: AtomicU32,
    today: NaiveDate,
}

fn token(user: Uuid, tenant: Uuid, schema: &str) -> String {
    let claims = json!({
        "sub": user.to_string(),
        "iat": chrono::Utc::now().timestamp(),
        "exp": chrono::Utc::now().timestamp() + 3600,
        "active_tenant_context": tenant.to_string(),
        "tenant_mappings": [{
            "tenant_id": tenant.to_string(),
            "schema_name": schema,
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

async fn world() -> Option<World> {
    let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
        eprintln!("standard_layout_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
    let name = format!("lm_sl_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
    global_catalog_migration::Migrator::up(&registry.catalog, None)
        .await
        .expect("catalog migrates");
    registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("authorization ddl");

    let tenant = Uuid::new_v4();
    let schema = format!("tenant_{}", &tenant.simple().to_string()[..10]);
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id,name,tier,db_connection_string,target_schema_name) \
             VALUES ('{tenant}','Layout','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    assert!(
        provision_startup_pool_tenant(&registry, tenant, &schema)
            .await
            .expect("provision")
            .success
    );
    registry
        .tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO {schema}.workspace_preferences \
             (base_currency,country,fiscal_year_start_month,business_type) VALUES ('INR','IN',4,'service')"
        ))
        .await
        .unwrap();
    let (owner, clerk) = (Uuid::new_v4(), Uuid::new_v4());
    let scopes = OWNER_SCOPES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    for (who, role) in [(owner, "COMPANY_OWNER"), (clerk, "DATA_ENTRY")] {
        registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{who}','{who}@layout.test','!external-auth','',''); \
                 INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
                 VALUES ('{who}','{tenant}','{role}',ARRAY[{scopes}]::text[])"
            ))
            .await
            .unwrap();
    }
    let mapped = identity::map_existing_tenant(&registry, tenant)
        .await
        .expect("map tenant");
    let entity = mapped.entity_id;
    let today = chrono::Utc::now().date_naive();

    let conn = registry.dedicated_tenant_pool_connection().await.unwrap();
    let tx = conn.begin().await.unwrap();
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .unwrap();
    let book = context::provision_primary_book(&tx, entity, "GL", "General ledger")
        .await
        .expect("book");
    for year in [today.year() - 1, today.year(), today.year() + 1] {
        let start = AccountingDate::parse(&format!("{year}-01-01")).unwrap();
        let end = AccountingDate::parse(&format!("{}-01-01", year + 1)).unwrap();
        let fy = context::create_fiscal_year(
            &tx,
            &context::NewFiscalYear {
                book_id: book.id,
                code: format!("FY{year}"),
                start_date: start,
                end_date: end,
            },
        )
        .await
        .expect("year");
        context::create_fiscal_period(
            &tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: fy.id,
                book_id: book.id,
                seq: year,
                name: format!("{year}"),
                start_date: start,
                end_date: end,
            },
        )
        .await
        .expect("period");
    }
    let chart: [(&str, &str, &str); 11] = [
        ("1000", "Current account", "ASSET"),
        ("1010", "Second account", "ASSET"),
        ("1200", "Receivables", "ASSET"),
        ("1210", "Vendor advances", "ASSET"),
        ("1400", "Tax receivable", "ASSET"),
        ("2100", "Payables", "LIABILITY"),
        ("2200", "Customer advances", "LIABILITY"),
        ("2300", "Tax payable", "LIABILITY"),
        ("4000", "Sales", "REVENUE"),
        ("5000", "Office expense", "EXPENSE"),
        ("5100", "Travel", "EXPENSE"),
    ];
    let mut accounts = HashMap::new();
    for (number, label, kind) in chart {
        let id = Uuid::new_v4();
        tx.execute_unprepared(&format!(
            "INSERT INTO chart_of_accounts \
             (id, account_number, account_name, account_type, current_balance, is_active) \
             VALUES ('{id}','{number}','{label}','{kind}',0,true)"
        ))
        .await
        .expect("account");
        accounts.insert(number, id);
    }
    for (role, number) in [
        ("AR_CONTROL", "1200"),
        ("AP_CONTROL", "2100"),
        ("CUSTOMER_ADVANCE", "2200"),
        ("VENDOR_ADVANCE", "1210"),
        ("REVENUE_DEFAULT", "4000"),
        ("EXPENSE_DEFAULT", "5000"),
        ("TAX_PAYABLE", "2300"),
        ("TAX_RECEIVABLE", "1400"),
    ] {
        tx.execute_unprepared(&format!(
            "INSERT INTO account_role_mappings \
             (account_role_mapping_id, entity_id, book_id, account_role, account_id) \
             VALUES ('{}','{entity}','{}','{role}','{}')",
            Uuid::new_v4(),
            book.id,
            accounts[number]
        ))
        .await
        .expect("role");
    }
    tx.execute_unprepared(
        "INSERT INTO tax_codes (code, name, jurisdiction, inclusive, components, is_active) VALUES \
         ('HA18','Hand GST 18','IN',false,'[{\"name\":\"CGST\",\"rate\":\"9\",\"account_number\":\"2300\"},{\"name\":\"SGST\",\"rate\":\"9\",\"account_number\":\"2300\"}]',true)",
    )
    .await
    .expect("tax code");
    let command = Uuid::new_v4();
    let (customer, vendor) = (Uuid::new_v4(), Uuid::new_v4());
    for (party, label, role) in [
        (customer, "Acme Corp", "CUSTOMER"),
        (vendor, "Supply Co", "VENDOR"),
    ] {
        tx.execute_unprepared(&format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
             created_command_id, created_by_kind, created_by_id) \
             VALUES ('{party}','{entity}','{label}','ORGANIZATION','{command}','USER','{owner}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}','{entity}','{party}','{role}','{command}')",
            Uuid::new_v4()
        ))
        .await
        .expect("party");
    }
    let (bank_a, bank_b) = (Uuid::new_v4(), Uuid::new_v4());
    let mut imports = HashMap::new();
    for (bank, label, ledger) in [(bank_a, "Main", "1000"), (bank_b, "Spare", "1010")] {
        let import = Uuid::new_v4();
        tx.execute_unprepared(&format!(
            "INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, display_name, \
             currency, external_ref_masked, connector, posting_role, ledger_account_id, status, \
             opened_command_id, opened_by_kind, opened_by_id) \
             VALUES ('{bank}','{entity}','{label}','{label}','INR','xxxx','MANUAL','LEDGER', \
             '{}','ACTIVE','{command}','USER','{owner}'); \
             INSERT INTO bank_imports (import_id, entity_id, bank_account_id, source_kind, \
             source_name, source_sha256, content, content_bytes, parser_name, parser_version, \
             mapping, status, staged_command_id, staged_by_kind, staged_by_id, committed_at) \
             VALUES ('{import}','{entity}','{bank}','CSV','seed','{:064x}','\\x00',1,'csv',1, \
             '{{}}','COMMITTED','{command}','USER','{owner}',NOW())",
            accounts[ledger],
            import.as_u128()
        ))
        .await
        .expect("bank account");
        imports.insert(bank, import);
    }
    tx.commit().await.unwrap();

    let ctx = authorization::resolve_rest(
        &registry,
        &TenantContext {
            user_id: owner.to_string(),
            tenant_id: tenant.to_string(),
            schema_name: schema.clone(),
            scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
        },
        &authorization::RequestSelection {
            entity_id: Some(entity),
            book_id: Some(book.id),
            correlation_id: Some("standard-layout".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner context");
    for (kind, code) in [
        (docs::DocumentKind::Invoice, "INV"),
        (docs::DocumentKind::Bill, "BIL"),
        (docs::DocumentKind::Quote, "QUO"),
        (docs::DocumentKind::CreditNote, "CRN"),
    ] {
        committed(
            docs::upsert_series(
                &registry,
                &ctx,
                &format!("series-{code}"),
                docs::SeriesUpsertSpec {
                    kind,
                    code: code.into(),
                    label: code.into(),
                    prefix: format!("{code}-"),
                    fiscal_profile: docs::FiscalProfile::Strict,
                    numbering_scope: docs::NumberingScope::Continuous,
                    next_number_start: 1,
                    requires_approval: false,
                    is_active: true,
                },
            )
            .await
            .expect("series"),
        );
    }
    let router = core_lib::app_router_with(Some(registry.clone()));
    Some(World {
        admin,
        name,
        token: token(owner, tenant, &schema),
        clerk_token: token(clerk, tenant, &schema),
        conn,
        router,
        schema,
        entity,
        book: book.id,
        ctx,
        accounts,
        customer,
        vendor,
        bank_a,
        bank_b,
        imports,
        registry,
        seq: AtomicU32::new(1),
        today,
    })
}

fn committed(execution: Execution) -> Value {
    match execution {
        Execution::Committed { receipt, .. } => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
            receipt.result.expect("result")
        }
        Execution::Replay { .. } => panic!("unexpected replay"),
    }
}

fn money(cents: i64) -> String {
    core_lib::render::format_money(&Decimal::new(cents, 2))
}

fn dec(value: &Value) -> Decimal {
    value
        .as_str()
        .unwrap_or_else(|| panic!("money is text, got {value}"))
        .parse()
        .expect("decimal")
}

impl World {
    fn next(&self) -> u32 {
        self.seq.fetch_add(1, Ordering::SeqCst)
    }

    fn days(&self, offset: i64) -> NaiveDate {
        if offset < 0 {
            self.today - Days::new(offset.unsigned_abs())
        } else {
            self.today + Days::new(offset as u64)
        }
    }

    async fn finish(self) {
        let World {
            admin,
            name,
            registry,
            conn,
            router,
            ..
        } = self;
        drop((registry, conn, router));
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }

    async fn sql(&self, sql: &str) -> Vec<Value> {
        let tx = self.conn.begin().await.unwrap();
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            self.schema
        ))
        .await
        .unwrap();
        let rows = tx
            .query_all(Statement::from_string(
                DatabaseBackend::Postgres,
                format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t"),
            ))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        tx.commit().await.unwrap();
        rows.iter()
            .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
            .collect()
    }

    async fn count(&self, sql: &str) -> i64 {
        self.sql(&format!("SELECT COUNT(*) AS n FROM ({sql}) c"))
            .await[0]["n"]
            .as_i64()
            .unwrap()
    }

    async fn exec(&self, sql: &str) {
        let tx = self.conn.begin().await.unwrap();
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            self.schema
        ))
        .await
        .unwrap();
        tx.execute_unprepared(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        tx.commit().await.unwrap();
    }

    async fn request(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("responds");
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        (status, body)
    }

    async fn get_as(&self, token: &str, path: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .uri(format!("/api/v2/finance/reads/{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("x-entity-id", self.entity.to_string())
            .header("x-book-id", self.book.to_string())
            .body(Body::empty())
            .unwrap();
        self.request(request).await
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.get_as(&self.token, path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    async fn items(&self, path: &str) -> Vec<Value> {
        self.get(path).await["items"]
            .as_array()
            .expect("items")
            .clone()
    }

    /// Every row of a paged read, following `next_cursor`.
    async fn all(&self, path: &str, limit: i64) -> Vec<Value> {
        let join = if path.contains('?') { '&' } else { '?' };
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut url = format!("{path}{join}limit={limit}");
            if let Some(c) = &cursor {
                url.push_str(&format!("&cursor={c}"));
            }
            let page = self.get(&url).await;
            out.extend(page["items"].as_array().unwrap().clone());
            match page["next_cursor"].as_str() {
                Some(next) => cursor = Some(next.to_string()),
                None => return out,
            }
        }
    }

    async fn command_as(
        &self,
        token: &str,
        op: &str,
        key: &str,
        payload: Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method("POST")
            .uri(format!("/api/v2/finance/commands/{op}"))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("x-entity-id", self.entity.to_string())
            .header("x-book-id", self.book.to_string())
            .body(Body::from(
                json!({"idempotency_key": key, "payload": payload}).to_string(),
            ))
            .unwrap();
        self.request(request).await
    }

    /// The result of a command that must succeed.
    async fn run(&self, op: &str, payload: Value) -> Value {
        let key = format!("{op}-{}", self.next());
        let (status, body) = self.command_as(&self.token, op, &key, payload).await;
        assert_eq!(status, StatusCode::OK, "{op}: {body}");
        assert_eq!(body["state"], "SUCCEEDED", "{op}: {body}");
        body["receipt"]["result"].clone()
    }

    /// A committed statement line.
    async fn line(&self, bank: Uuid, date: NaiveDate, cents: i64, money_in: bool) -> Uuid {
        let (line, row, command) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let import = self.imports[&bank];
        let direction = if money_in { "CREDIT" } else { "DEBIT" };
        let index = self.next();
        let amount = money(cents);
        let entity = self.entity;
        self.exec(&format!(
            "INSERT INTO bank_import_rows (staged_row_id, import_id, entity_id, bank_account_id, \
             row_index, source_row_key, raw, status) \
             VALUES ('{row}','{import}','{entity}','{bank}',{index},'{:064x}','{{}}','COMMITTED'); \
             INSERT INTO bank_statement_lines (bank_line_id, import_id, staged_row_id, entity_id, \
             bank_account_id, source_row_key, line_fingerprint, booking_date, amount, currency, \
             direction, description, raw, commit_command_id) \
             VALUES ('{line}','{import}','{row}','{entity}','{bank}','{:064x}','{:064x}','{date}', \
             {amount},'INR','{direction}','Statement line {index}','{{}}','{command}')",
            row.as_u128(),
            line.as_u128(),
            line.as_u128(),
        ))
        .await;
        line
    }

    fn categorize_payload(&self, line: Uuid, account: &str) -> Value {
        json!({
            "bank_line_id": line, "book_id": self.book,
            "account_id": self.accounts[account], "memo": "Filed from the bank",
        })
    }

    fn expense_payload(&self, bank: Uuid, cents: i64) -> Value {
        json!({
            "book_id": self.book, "bank_account_id": bank,
            "expense_date": self.today.to_string(), "currency": "INR",
            "amount": money(cents), "account_id": self.accounts["5000"],
            "memo": "Paid expense",
        })
    }

    /// The signed movement a journal makes on one account, and whether the
    /// journal balances.
    async fn movement(&self, journal: &str, account: &str) -> (Decimal, bool) {
        let rows = self
            .sql(&format!(
                "SELECT account_id::text AS account, debit_amount::text AS debit, \
                 credit_amount::text AS credit FROM book_journal_lines WHERE journal_id = '{journal}'"
            ))
            .await;
        assert!(!rows.is_empty(), "journal {journal} has lines");
        let target = self.accounts[account].to_string();
        let (mut moved, mut net) = (Decimal::ZERO, Decimal::ZERO);
        for r in &rows {
            let signed = dec(&r["debit"]) - dec(&r["credit"]);
            net += signed;
            if r["account"] == target.as_str() {
                moved += signed;
            }
        }
        (moved, net.is_zero())
    }

    /// A draft document with one untaxed line.
    async fn draft(&self, kind: docs::DocumentKind, cents: i64, due: NaiveDate) -> Uuid {
        let n = self.next();
        let (party, account) = match kind {
            docs::DocumentKind::Bill => (self.vendor, "5000"),
            _ => (self.customer, "4000"),
        };
        let result = committed(
            docs::draft_document(
                &self.registry,
                &self.ctx,
                &format!("draft-{n}"),
                docs::DraftSpec {
                    kind,
                    party_id: party,
                    book_id: self.book,
                    series_id: None,
                    currency: "INR".into(),
                    payment_terms_id: None,
                    due_date: Some(AccountingDate::from_naive(due)),
                    original_header_id: None,
                    independent_credit_reason: (kind == docs::DocumentKind::CreditNote)
                        .then(|| "goodwill".to_string()),
                    doc_discount_percent: None,
                    doc_discount_amount: None,
                    memo: "work".into(),
                    source_channel: "API".into(),
                    lines: vec![docs::DraftLineSpec {
                        catalog_item_id: None,
                        description: "Work".into(),
                        quantity: "1".into(),
                        unit_price: money(cents),
                        uom_code: None,
                        discount_percent: None,
                        tax_code: None,
                        tax_mode: None,
                        account_id: Some(self.accounts[account]),
                        dimension_set_id: None,
                        source_line_ref: None,
                        tax: Default::default(),
                    }],
                    tax: Default::default(),
                },
            )
            .await
            .expect("draft"),
        );
        result["header_id"].as_str().unwrap().parse().unwrap()
    }

    async fn issue(&self, header: Uuid, on: NaiveDate) {
        let n = self.next();
        committed(
            docs::issue_document(
                &self.registry,
                &self.ctx,
                &format!("issue-{n}"),
                docs::IssueSpec {
                    header_id: header,
                    expected_version: self.version(header).await,
                    series_id: None,
                    book_id: Some(self.book),
                    accounting_date: AccountingDate::from_naive(on),
                    issue_date: None,
                    approval_id: None,
                    rate_version_id: None,
                },
            )
            .await
            .expect("issue"),
        );
    }

    async fn version(&self, header: Uuid) -> i64 {
        self.sql(&format!(
            "SELECT row_version FROM commercial_headers_v2 WHERE header_id = '{header}'"
        ))
        .await[0]["row_version"]
            .as_i64()
            .unwrap()
    }

    /// Money recorded against an issued invoice or bill.
    async fn pay(&self, header: Uuid, kind: docs::DocumentKind, cents: i64) {
        let n = self.next();
        let (table, party, account) = match kind {
            docs::DocumentKind::Bill => ("ap_open_items", self.vendor, "1000"),
            _ => ("ar_open_items", self.customer, "1000"),
        };
        let item: Uuid = self
            .sql(&format!(
                "SELECT open_item_id::text AS id FROM {table} WHERE origin_header_id = '{header}'"
            ))
            .await[0]["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let spec = settlements::RecordSpec {
            source_ref: format!("pay-{n}"),
            amount: Decimal::new(cents, 2),
            currency: "INR".into(),
            party_id: party,
            book_id: self.book,
            funding_account_id: self.accounts[account],
            accounting_date: AccountingDate::from_naive(self.today),
            channel: settlements::PaymentChannel::Manual,
            evidence_id: None,
            provider_source: None,
            beneficiary_id: None,
            targets: vec![settlements::PaymentTarget {
                open_item_id: item,
                amount: Decimal::new(cents, 2),
            }],
        };
        let key = format!("record-{n}");
        let done = if kind == docs::DocumentKind::Bill {
            settlements::service::record_payment(&self.registry, &self.ctx, &key, spec).await
        } else {
            settlements::service::record_receipt(&self.registry, &self.ctx, &key, spec).await
        };
        committed(done.expect("payment"));
    }

    async fn open_session(&self, bank: Uuid, from: NaiveDate, to: NaiveDate) -> Uuid {
        let n = self.next();
        let result = committed(
            recon::open_session(
                &self.registry,
                &self.ctx,
                &format!("session-{n}"),
                recon::types::OpenSessionSpec {
                    bank_account_id: bank,
                    window_start: AccountingDate::from_naive(from),
                    window_end: AccountingDate::from_naive(to),
                    opening_balance: Decimal::ZERO,
                    closing_balance: Decimal::ZERO,
                    statement_reference: None,
                },
            )
            .await
            .expect("session"),
        );
        result["session_id"].as_str().unwrap().parse().unwrap()
    }
}

fn one_to_one() -> TolerancePolicy {
    TolerancePolicy::new(
        "test",
        "1",
        Decimal::ZERO,
        10,
        20,
        3,
        5,
        100,
        [MatchRule::OneToOne].into_iter().collect(),
    )
    .expect("policy")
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

// ---------------------------------------------------------------------------
// properties
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Shape {
    Draft,
    Issued { due: i64 },
    PartPaid { due: i64 },
    Paid { due: i64 },
}

fn shape() -> impl Strategy<Value = (docs::DocumentKind, Shape, i64)> {
    let kind = prop_oneof![
        3 => Just(docs::DocumentKind::Invoice),
        3 => Just(docs::DocumentKind::Bill),
        1 => Just(docs::DocumentKind::Quote),
        1 => Just(docs::DocumentKind::CreditNote),
    ];
    let shape = prop_oneof![
        Just(Shape::Draft),
        (-20i64..20).prop_map(|due| Shape::Issued { due }),
        (-20i64..20).prop_map(|due| Shape::PartPaid { due }),
        (-20i64..20).prop_map(|due| Shape::Paid { due }),
    ];
    (kind, shape, 100i64..500_000)
}

async fn make_document(w: &World, kind: docs::DocumentKind, shape: Shape, cents: i64) {
    let due = match shape {
        Shape::Draft => 0,
        Shape::Issued { due } | Shape::PartPaid { due } | Shape::Paid { due } => due,
    };
    // Issued before it falls due.
    let header = w.draft(kind, cents, w.days(due)).await;
    if matches!(shape, Shape::Draft) {
        return;
    }
    w.issue(header, w.days(due.min(0))).await;
    let payable = matches!(kind, docs::DocumentKind::Invoice | docs::DocumentKind::Bill);
    match shape {
        Shape::PartPaid { .. } if payable => w.pay(header, kind, cents / 2).await,
        Shape::Paid { .. } if payable => w.pay(header, kind, cents).await,
        _ => {}
    }
}

/// Property 1: `status_totals` counts and totals equal the sum of the
/// `list_with_status` rows of that bucket. Validates: Requirements 3.1
#[test]
fn property_1_status_totals_equal_the_listed_rows() {
    property(shape(), |w, (kind, shape, cents)| {
        Box::pin(async move {
            make_document(w, kind, shape, cents).await;
            let name = kind.as_str();
            let mut expected: BTreeMap<(String, String), (i64, Decimal)> = BTreeMap::new();
            for row in w
                .all(&format!("commercial/list_with_status?kind={name}"), 40)
                .await
            {
                let bucket = row["display_status"].as_str().unwrap().to_string();
                let amount = match bucket.as_str() {
                    "AWAITING_PAYMENT" | "OVERDUE" => dec(&row["outstanding_amount"]),
                    _ if row["status"] == "DRAFT" => dec(&row["lines_gross_total"]),
                    _ => dec(&row["gross_total"]),
                };
                let key = (row["currency"].as_str().unwrap().to_string(), bucket);
                let entry = expected.entry(key).or_default();
                entry.0 += 1;
                entry.1 += amount;
            }
            let got: BTreeMap<(String, String), (i64, Decimal)> = w
                .items(&format!("commercial/status_totals?kind={name}"))
                .await
                .iter()
                .map(|t| {
                    (
                        (
                            t["currency"].as_str().unwrap().to_string(),
                            t["bucket"].as_str().unwrap().to_string(),
                        ),
                        (t["count"].as_i64().unwrap(), dec(&t["total"])),
                    )
                })
                .collect();
            assert_eq!(got, expected);
            // A bucket filter lists exactly that bucket.
            if let Some(((_, bucket), (count, _))) = expected.iter().next() {
                let rows = w
                    .all(
                        &format!("commercial/list_with_status?kind={name}&bucket={bucket}"),
                        7,
                    )
                    .await;
                assert_eq!(rows.len() as i64, *count);
                assert!(rows.iter().all(|r| r["display_status"] == bucket.as_str()));
            }
        })
    });
}

/// Property 2: a row is `OVERDUE` exactly when it has an outstanding amount and
/// its due date is before today; `PAID` exactly when its open item is settled.
/// Validates: Requirements 3.1
#[test]
fn property_2_overdue_and_paid_follow_the_open_item() {
    property(shape(), |w, (kind, shape, cents)| {
        Box::pin(async move {
            make_document(w, kind, shape, cents).await;
            let settled: Vec<String> = w
                .sql(
                    "SELECT origin_header_id::text AS id FROM ar_open_items WHERE lifecycle = 'SETTLED' \
                     UNION ALL \
                     SELECT origin_header_id::text FROM ap_open_items WHERE lifecycle = 'SETTLED'",
                )
                .await
                .iter()
                .map(|r| r["id"].as_str().unwrap().to_string())
                .collect();
            for row in w
                .all(
                    &format!("commercial/list_with_status?kind={}", kind.as_str()),
                    200,
                )
                .await
            {
                let status = row["display_status"].as_str().unwrap();
                let outstanding = row["outstanding_amount"]
                    .as_str()
                    .map(|_| dec(&row["outstanding_amount"]))
                    .unwrap_or_default();
                let past = row["due_date"]
                    .as_str()
                    .is_some_and(|d| d.parse::<NaiveDate>().unwrap() < w.today);
                assert_eq!(
                    status == "OVERDUE",
                    outstanding > Decimal::ZERO && past,
                    "{row}"
                );
                let id = row["header_id"].as_str().unwrap().to_string();
                assert_eq!(status == "PAID", settled.contains(&id), "{row}");
            }
        })
    });
}

/// Property 3: `account_summaries.to_review_count` equals the number of
/// `review_queue` rows for that account. Validates: Requirements 4.1, 4.2
#[test]
fn property_3_to_review_count_matches_the_queue() {
    let strategy = (
        any::<bool>(),
        any::<bool>(),
        1i64..90_000,
        0i64..20,
        any::<bool>(),
    );
    property(strategy, |w, (first, money_in, cents, age, file_it)| {
        Box::pin(async move {
            let bank = if first { w.bank_a } else { w.bank_b };
            let line = w.line(bank, w.days(-age), cents, money_in).await;
            if file_it {
                let account = if money_in { "4000" } else { "5000" };
                w.run(
                    "banking.line.categorize",
                    w.categorize_payload(line, account),
                )
                .await;
            }
            for summary in w.items("banking/account_summaries").await {
                let id = summary["bank_account_id"].as_str().unwrap();
                let queue = w
                    .all(&format!("banking/review_queue?bank_account_id={id}"), 9)
                    .await;
                assert_eq!(
                    summary["to_review_count"].as_i64().unwrap(),
                    queue.len() as i64,
                    "{summary}"
                );
            }
        })
    });
}

/// Property 4: categorising the same line twice posts one entry.
/// Validates: Requirements 4.3
#[test]
fn property_4_a_line_is_categorised_once() {
    let strategy = (1i64..90_000, any::<bool>(), any::<bool>(), any::<bool>());
    property(strategy, |w, (cents, money_in, with_session, same_key)| {
        Box::pin(async move {
            // Each case has a day of its own, so a session covers one line.
            let day = w.days(-i64::from(w.next() % 300) - 1);
            let bank = if with_session { w.bank_b } else { w.bank_a };
            let line = w.line(bank, day, cents, money_in).await;
            if with_session
                && w.count("SELECT 1 FROM recon_sessions WHERE status = 'OPEN'")
                    .await
                    == 0
            {
                w.open_session(bank, w.days(-400), w.today).await;
            }
            let payload = w.categorize_payload(line, if money_in { "4000" } else { "5000" });
            let before = w.count("SELECT 1 FROM book_journals").await;
            let op = "banking.line.categorize";
            let key = format!("twice-{}", w.next());
            let (status, first) = w.command_as(&w.token, op, &key, payload.clone()).await;
            assert_eq!(status, StatusCode::OK, "{first}");
            let key = if same_key {
                key
            } else {
                format!("{key}-again")
            };
            let (status, second) = w.command_as(&w.token, op, &key, payload).await;
            assert_eq!(status, StatusCode::OK, "{second}");
            assert_eq!(second["replayed"], same_key);
            assert_eq!(
                first["receipt"]["result"]["journal_id"],
                second["receipt"]["result"]["journal_id"]
            );
            if !same_key {
                assert_eq!(second["receipt"]["result"]["deduplicated"], true);
            }
            assert_eq!(w.count("SELECT 1 FROM book_journals").await, before + 1);
            assert_eq!(
                w.count(&format!(
                    "SELECT 1 FROM bank_statement_lines WHERE bank_line_id = '{line}' \
                     AND recon_status = 'MATCHED'"
                ))
                .await,
                1
            );
            // A different account is not the same request.
            let other = w.categorize_payload(line, "5100");
            let key = format!("other-{}", w.next());
            let (status, body) = w.command_as(&w.token, op, &key, other).await;
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
        })
    });
}

#[derive(Debug, Clone, Copy)]
enum Entry {
    Categorize {
        money_in: bool,
        party: bool,
        tax: bool,
    },
    Expense {
        vendor: bool,
        tax: bool,
    },
}

/// Property 5: a recorded or categorised entry balances and moves the bank
/// account by exactly the amount. Validates: Requirements 4.3, 4.4
#[test]
fn property_5_entries_balance_and_move_the_bank_by_the_amount() {
    let entry = prop_oneof![
        (any::<bool>(), any::<bool>(), any::<bool>()).prop_map(|(money_in, party, tax)| {
            Entry::Categorize {
                money_in,
                party,
                tax,
            }
        }),
        (any::<bool>(), any::<bool>()).prop_map(|(vendor, tax)| Entry::Expense { vendor, tax }),
    ];
    property((entry, 100i64..1_000_000), |w, (entry, cents)| {
        Box::pin(async move {
            // Distinct amounts: an unmatched expense must not make a later line
            // look already recorded.
            let cents = cents * 1000 + i64::from(w.next() % 1000);
            let amount = Decimal::new(cents, 2);
            let (result, money_in, document) = match entry {
                Entry::Categorize {
                    money_in,
                    party,
                    tax,
                } => {
                    let line = w.line(w.bank_a, w.today, cents, money_in).await;
                    let mut payload =
                        w.categorize_payload(line, if money_in { "4000" } else { "5000" });
                    // A tax code needs a party.
                    let party = party || tax;
                    if party {
                        payload["party_id"] = json!(if money_in { w.customer } else { w.vendor });
                    }
                    if tax {
                        payload["tax_code"] = json!("HA18");
                    }
                    let document = tax || (party && !money_in);
                    (
                        w.run("banking.line.categorize", payload).await,
                        money_in,
                        document,
                    )
                }
                Entry::Expense { vendor, tax } => {
                    let vendor = vendor || tax;
                    let mut payload = w.expense_payload(w.bank_a, cents);
                    if vendor {
                        payload["vendor_party_id"] = json!(w.vendor);
                        payload["reference"] = json!(format!("R-{}", w.next()));
                    }
                    if tax {
                        payload["tax_code"] = json!("HA18");
                    }
                    let result = w.run("purchases.expense.record", payload).await;
                    assert_eq!(!result["payment_id"].is_null(), vendor, "{result}");
                    (result, false, vendor)
                }
            };
            assert_eq!(!result["header_id"].is_null(), document, "{result}");
            assert!(result["journal_number"].as_i64().unwrap() > 0);
            let journal = result["journal_id"].as_str().unwrap();
            let (moved, balanced) = w.movement(journal, "1000").await;
            assert!(balanced);
            assert_eq!(moved, if money_in { amount } else { -amount });
            if let Some(header) = result["header_id"].as_str() {
                // The document is paid in full by that same money, and every
                // journal the command wrote balances.
                let open = w
                    .count(&format!(
                        "SELECT 1 FROM ar_open_items WHERE origin_header_id = '{header}' AND lifecycle = 'SETTLED' \
                         UNION ALL SELECT 1 FROM ap_open_items WHERE origin_header_id = '{header}' AND lifecycle = 'SETTLED'"
                    ))
                    .await;
                assert_eq!(open, 1);
            }
            assert_eq!(
                w.count(
                    "SELECT journal_id FROM book_journal_lines GROUP BY journal_id \
                     HAVING SUM(debit_amount) <> SUM(credit_amount)"
                )
                .await,
                0
            );
        })
    });
}

/// Property 6: no new read returns another entity's rows.
/// Validates: Requirements 1.7
#[test]
fn property_6_new_reads_are_entity_scoped() {
    property(any::<u128>(), |w, raw| {
        Box::pin(async move {
            // Seed once so there is something that could leak.
            if w.count("SELECT 1 FROM commercial_headers_v2").await == 0 {
                make_document(
                    w,
                    docs::DocumentKind::Invoice,
                    Shape::Issued { due: -3 },
                    5000,
                )
                .await;
                make_document(w, docs::DocumentKind::Bill, Shape::Paid { due: 3 }, 700).await;
                w.line(w.bank_a, w.today, 900, true).await;
            }
            let stranger = Uuid::from_u128(raw);
            prop_other(w, stranger).await;
        })
    });
}

/// Run every new query as an entity that owns nothing.
async fn prop_other(w: &World, stranger: Uuid) {
    use sea_orm::Value as Db;
    let text = |s: &str| Db::String(Some(Box::new(s.to_string())));
    let none = || Db::String(None);
    let me = stranger.to_string();
    let today = w.today.to_string();
    let int = |n: i64| Db::BigInt(Some(n));
    let params = |name: &str| -> Option<Vec<Db>> {
        let docs = vec![text(&me), none(), none(), text("%"), text(&today)];
        Some(match name {
            "account_summaries" => vec![text(&me)],
            "review_queue" => vec![text(&me), none(), none(), none(), int(50)],
            "list_with_status" => [docs, vec![none(), none(), none(), int(50)]].concat(),
            "status_totals" | "search_records_documents" => docs,
            "search_records_contacts" => vec![text(&me), text("%")],
            "cash_flow_monthly" | "income_statement_monthly" => {
                vec![text(&me), text(&today), int(6)]
            }
            "list_payments" => vec![text(&me), none(), none(), none(), none(), none(), int(50)],
            "search_parties" => vec![text(&me), none(), none(), none(), none(), none(), int(50)],
            _ => return None,
        })
    };
    let tx = w.conn.begin().await.unwrap();
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        w.schema
    ))
    .await
    .unwrap();
    let mut checked = 0;
    for (name, sql, _) in core_lib::api::v2::suite::reads::all_queries() {
        let Some(values) = params(&name) else {
            continue;
        };
        let rows = tx
            .query_all(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                format!("SELECT 1 AS present FROM ({sql}) t"),
                values,
            ))
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(rows.is_empty(), "{name} returned another entity's rows");
        checked += 1;
    }
    assert_eq!(checked, 10);
    tx.commit().await.unwrap();
}

/// Property 7: every new command has an authority entry and a Copilot reach
/// decision. Validates: Requirements 4.5
#[test]
fn property_7_new_commands_are_governed() {
    for op in [quick_entry::OP_CATEGORIZE, quick_entry::OP_EXPENSE] {
        let policy = authority::policy_for(op).expect("authority entry");
        assert!(!policy.capabilities.is_empty(), "{op}");
        // Offered since ADR-0011's amendment of 8 December 2026, and only as a
        // tool a person approves on every call.
        assert_eq!(
            decision_for(op).expect("reach decision").decision,
            Decision::Offer
        );
        assert_eq!(
            registry::review_for_op(op),
            Review::Always,
            "{op} is never run by a model without a person"
        );
    }
}

/// Property 8: `cash_flow_monthly.net` equals `cash_in - cash_out` for every
/// row. Validates: Requirements 2.1, 2.4
#[test]
fn property_8_net_cash_is_in_less_out() {
    let strategy = (100i64..900_000, any::<bool>(), 0i64..200, 1i64..=24);
    property(strategy, |w, (cents, money_in, age, months)| {
        Box::pin(async move {
            let line = w.line(w.bank_a, w.days(-age), cents, money_in).await;
            w.run(
                "banking.line.categorize",
                w.categorize_payload(line, if money_in { "4000" } else { "5000" }),
            )
            .await;
            for read in ["cash_flow_monthly", "income_statement_monthly"] {
                let rows = w.items(&format!("reporting/{read}?months={months}")).await;
                assert_eq!(rows.len() as i64, months);
                assert!(rows
                    .windows(2)
                    .all(|p| p[0]["month"].as_str() < p[1]["month"].as_str()));
                for row in rows {
                    let (a, b, net) = if read == "cash_flow_monthly" {
                        ("cash_in", "cash_out", "net")
                    } else {
                        ("income", "expense", "net_profit")
                    };
                    assert_eq!(dec(&row[net]), dec(&row[a]) - dec(&row[b]), "{row}");
                }
            }
        })
    });
}

// ---------------------------------------------------------------------------
// examples
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn categorising_keeps_reconciliation_sessions_consistent() {
    let Some(w) = world().await else { return };
    // Filed with no session, then a session opens over it.
    let early = w.line(w.bank_a, w.days(-10), 5_000, true).await;
    w.run(
        "banking.line.categorize",
        w.categorize_payload(early, "4000"),
    )
    .await;
    let session = w.open_session(w.bank_a, w.days(-30), w.today).await;
    let resolution = |line: Uuid| {
        format!(
            "SELECT resolution FROM recon_session_lines WHERE session_id = '{session}' \
             AND bank_line_id = '{line}'"
        )
    };
    assert_eq!(w.sql(&resolution(early)).await[0]["resolution"], "ADJUSTED");

    // A line landing in the open session's window, filed straight away.
    let late = w.line(w.bank_a, w.days(-5), 5_000, false).await;
    let queue = w.items("banking/review_queue").await;
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0]["open_session_id"], session.to_string());
    assert_eq!(queue[0]["direction"], "OUT");
    assert_eq!(queue[0]["amount"], "50.0000");
    assert!(queue[0]["suggestion"].is_null());
    w.run(
        "banking.line.categorize",
        w.categorize_payload(late, "5000"),
    )
    .await;
    assert_eq!(w.sql(&resolution(late)).await[0]["resolution"], "ADJUSTED");
    let row = w
        .sql(&format!(
            "SELECT lines_total, lines_resolved FROM recon_sessions WHERE session_id = '{session}'"
        ))
        .await;
    assert_eq!(row[0]["lines_total"], 2);
    assert_eq!(row[0]["lines_resolved"], 2);
    // In and out cancel, so the session closes with every line explained.
    committed(
        recon::close_session(
            &w.registry,
            &w.ctx,
            "close-it",
            recon::types::CloseSpec {
                session_id: session,
                expected_version: None,
            },
        )
        .await
        .expect("close"),
    );
    let books = w.items("banking/account_summaries").await;
    let main = books.iter().find(|b| b["display_name"] == "Main").unwrap();
    assert_eq!(main["book_balance"], "0.0000");
    assert_eq!(main["to_review_count"], 0);
    assert_eq!(main["funding_account_id"], w.accounts["1000"].to_string());
    w.finish().await;
}

/// Two people filing the same line at once still post one entry.
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_categorisations_post_one_entry() {
    let Some(w) = world().await else { return };
    for round in 0..8 {
        let line = w.line(w.bank_a, w.today, 1_000 + round, false).await;
        let payload = w.categorize_payload(line, "5000");
        let op = "banking.line.categorize";
        let (a, b) = (format!("a-{round}"), format!("b-{round}"));
        let (first, second) = tokio::join!(
            w.command_as(&w.token, op, &a, payload.clone()),
            w.command_as(&w.token, op, &b, payload.clone()),
        );
        let ok = [&first, &second]
            .iter()
            .filter(|(status, _)| *status == StatusCode::OK)
            .count();
        assert!(ok >= 1, "{first:?} {second:?}");
        // A loser that did not read the winner's record is told to retry.
        for (status, body) in [&first, &second] {
            assert!(
                *status == StatusCode::OK || *status == StatusCode::CONFLICT,
                "{body}"
            );
        }
    }
    assert_eq!(w.count("SELECT 1 FROM book_journals").await, 8);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_steps_authority_and_refusals_hold() {
    let Some(w) = world().await else { return };
    let journals = || w.count("SELECT 1 FROM book_journals");
    let numbers = || w.count("SELECT 1 FROM commercial_headers_v2");
    let line = w.line(w.bank_a, w.today, 4_200, false).await;
    // A clerk may match and record payments but neither post nor approve.
    for (op, payload) in [
        (
            "banking.line.categorize",
            w.categorize_payload(line, "5000"),
        ),
        (
            "purchases.expense.record",
            w.expense_payload(w.bank_a, 4_200),
        ),
        ("purchases.expense.record", {
            let mut p = w.expense_payload(w.bank_a, 4_200);
            p["vendor_party_id"] = json!(w.vendor);
            p
        }),
    ] {
        let key = format!("clerk-{}", w.next());
        let (status, body) = w.command_as(&w.clerk_token, op, &key, payload).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{op}: {body}");
    }
    assert_eq!((journals().await, numbers().await), (0, 0));

    // Tax needs a party; a foreign currency needs a rate.
    let mut taxed = w.expense_payload(w.bank_a, 4_200);
    taxed["tax_code"] = json!("HA18");
    let (status, body) = w
        .command_as(&w.token, "purchases.expense.record", "tax-no-vendor", taxed)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["reason"], "vendor_required_for_tax");
    let mut foreign = w.expense_payload(w.bank_a, 4_200);
    foreign["currency"] = json!("USD");
    let (status, body) = w
        .command_as(&w.token, "purchases.expense.record", "foreign", foreign)
        .await;
    assert!(status.is_client_error(), "{body}");

    // A series that requires approval is not skipped.
    w.exec("UPDATE commercial_document_series SET requires_approval = TRUE WHERE document_kind = 'BILL'")
        .await;
    let mut billed = w.expense_payload(w.bank_a, 4_200);
    billed["vendor_party_id"] = json!(w.vendor);
    let (status, body) = w
        .command_as(
            &w.token,
            "purchases.expense.record",
            "needs-approval",
            billed,
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "APPROVAL_REQUIRED");
    assert_eq!((journals().await, numbers().await), (0, 0));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_search_balances_and_payments() {
    let Some(w) = world().await else { return };
    let invoice = w
        .draft(docs::DocumentKind::Invoice, 11_800, w.days(-2))
        .await;
    w.issue(invoice, w.days(-9)).await;
    let bill = w.draft(docs::DocumentKind::Bill, 2_000, w.days(9)).await;
    w.issue(bill, w.today).await;
    make_document(&w, docs::DocumentKind::Quote, Shape::Draft, 500).await;
    w.pay(invoice, docs::DocumentKind::Invoice, 1_800).await;
    let mut expense = w.expense_payload(w.bank_a, 900);
    expense["vendor_party_id"] = json!(w.vendor);
    expense["reference"] = json!("RCPT-9");
    w.run("purchases.expense.record", expense).await;

    let received = w
        .items("settlements/list_payments?direction=RECEIVED")
        .await;
    assert_eq!(received.len(), 1);
    assert_eq!(received[0]["direction"], "RECEIVED");
    assert_eq!(received[0]["amount"], "18.0000");
    assert_eq!(received[0]["party_name"], "Acme Corp");
    let made = w.items("settlements/list_payments?direction=MADE").await;
    assert_eq!(made.len(), 1);
    assert_eq!(made[0]["reference"], "RCPT-9");
    assert_eq!(made[0]["status"], "RECORDED");
    assert_eq!(w.all("settlements/list_payments", 1).await.len(), 2);

    let parties = w.items("commercial/search_parties").await;
    let by_name = |n: &str| parties.iter().find(|p| p["display_name"] == n).unwrap();
    assert_eq!(
        by_name("Acme Corp")["balances"],
        json!([{"currency": "INR", "receivable": "100.0000", "payable": "0.0000"}])
    );
    assert_eq!(
        by_name("Supply Co")["balances"],
        json!([{"currency": "INR", "receivable": "0.0000", "payable": "20.0000"}])
    );

    let found = w.items("core/search_records?q=acme").await;
    let kinds: Vec<&str> = found.iter().map(|f| f["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["INVOICE", "QUOTE", "CONTACT"]);
    assert_eq!(found[0]["subtitle"], "Acme Corp");
    assert_eq!(found[0]["status"], "OVERDUE");
    assert_eq!(found[0]["amount"], "118.0000");
    let travel = w.items("core/search_records?q=travel").await;
    assert_eq!(travel.len(), 1);
    assert_eq!(travel[0]["kind"], "ACCOUNT");
    assert!(w.items("core/search_records?q=%20").await.is_empty());

    // A reconciliation suggestion is named on the queue row.
    let line = w.line(w.bank_a, w.today, 10_000, true).await;
    let session = w.open_session(w.bank_a, w.days(-1), w.today).await;
    committed(
        recon::generate_candidates_command(
            &w.registry,
            &w.ctx,
            "generate",
            recon::types::GenerateSpec {
                session_id: session,
                policy: one_to_one(),
            },
        )
        .await
        .expect("generate"),
    );
    let queue = w.items("banking/review_queue").await;
    assert_eq!(queue[0]["bank_line_id"], line.to_string());
    let suggestion = &queue[0]["suggestion"];
    assert!(
        suggestion["label"]
            .as_str()
            .is_some_and(|l| l.starts_with("Invoice INV-")),
        "{}",
        queue[0]
    );
    assert_eq!(suggestion["session_id"], session.to_string());
    // Copilot reaches the same reads through the generated registry.
    for (name, query) in [
        ("banking.account_summaries", json!({})),
        ("banking.review_queue", json!({})),
        ("commercial.list_with_status", json!({"kind": "INVOICE"})),
        ("commercial.status_totals", json!({"kind": "BILL"})),
        ("reporting.cash_flow_monthly", json!({"months": 3})),
        ("reporting.income_statement_monthly", json!({})),
        ("settlements.list_payments", json!({"direction": "MADE"})),
        ("core.search_records", json!({"q": "acme"})),
    ] {
        let out = core_lib::copilot::read_registry::run(
            &w.registry,
            &w.ctx,
            name,
            query.as_object().unwrap().clone(),
        )
        .await
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(
            !out["data"]["items"].as_array().expect("items").is_empty(),
            "{name}: {out}"
        );
    }
    w.finish().await;
}

/// Money recorded before (or after) its statement line arrives is matched to
/// the recorded entry, never posted a second time. Validates: Requirements 4.3
#[tokio::test(flavor = "multi_thread")]
async fn money_already_recorded_is_matched_not_posted_again() {
    let Some(w) = world().await else { return };
    let op = "banking.line.categorize";
    let session = w.open_session(w.bank_b, w.days(-30), w.today).await;
    let match_to = |line: Uuid, journal: &str| json!({"bank_line_id": line, "book_id": w.book, "match_journal_id": journal});
    let journals = || w.count("SELECT 1 FROM book_journals");
    let mut cents = 1_000;
    for vendor in [false, true] {
        for statement_first in [false, true] {
            for in_session in [false, true] {
                cents += 137;
                let bank = if in_session { w.bank_b } else { w.bank_a };
                let mut expense = w.expense_payload(bank, cents);
                if vendor {
                    expense["vendor_party_id"] = json!(w.vendor);
                }
                let early = if statement_first {
                    Some(w.line(bank, w.today, cents, false).await)
                } else {
                    None
                };
                let recorded = w.run("purchases.expense.record", expense).await;
                let line = match early {
                    Some(line) => line,
                    None => w.line(bank, w.days(-2), cents, false).await,
                };
                let journal = recorded["journal_id"].as_str().unwrap().to_string();
                let row = |queue: Vec<Value>, line: Uuid| {
                    queue
                        .into_iter()
                        .find(|r| r["bank_line_id"] == line.to_string())
                        .expect("the line awaits review")
                };
                let offered = row(w.items("banking/review_queue?limit=200").await, line);
                assert_eq!(
                    offered["recorded_entry"]["journal_id"], journal,
                    "{offered}"
                );
                assert_eq!(
                    offered["recorded_entry"]["journal_number"],
                    recorded["journal_number"]
                );
                let label = offered["recorded_entry"]["label"]
                    .as_str()
                    .unwrap_or_default();
                assert!(!label.contains("quick:"), "internal key shown: {label}");

                let before = journals().await;
                let key = format!("refused-{}", w.next());
                let posting = w.categorize_payload(line, "5000");
                let (status, body) = w.command_as(&w.token, op, &key, posting).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
                assert_eq!(
                    body["error"]["reason"],
                    format!("already_recorded:{journal}")
                );

                let matched = w.run(op, match_to(line, &journal)).await;
                assert_eq!(matched["journal_id"], journal);
                assert_eq!(matched["deduplicated"], false);
                let again = w.run(op, match_to(line, &journal)).await;
                assert_eq!(again["deduplicated"], true);
                assert_eq!(journals().await, before, "matching posts nothing");
                if in_session {
                    let resolved = w
                        .sql(&format!(
                            "SELECT resolution FROM recon_session_lines \
                             WHERE session_id = '{session}' AND bank_line_id = '{line}'"
                        ))
                        .await;
                    assert_eq!(resolved[0]["resolution"], "ADJUSTED");
                }

                // A second identical line is a new payment: the entry is taken.
                let twin = w.line(bank, w.today, cents, false).await;
                if in_session && vendor {
                    let n = w.next();
                    committed(
                        recon::generate_candidates_command(
                            &w.registry,
                            &w.ctx,
                            &format!("generate-{n}"),
                            recon::types::GenerateSpec {
                                session_id: session,
                                policy: one_to_one(),
                            },
                        )
                        .await
                        .expect("generate"),
                    );
                }
                let free = row(w.items("banking/review_queue?limit=200").await, twin);
                assert!(free["recorded_entry"].is_null(), "{free}");
                assert!(free["suggestion"].is_null(), "{free}");
                let key = format!("taken-{}", w.next());
                let (status, body) = w
                    .command_as(&w.token, op, &key, match_to(twin, &journal))
                    .await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
                assert_eq!(body["error"]["reason"], "entry_cannot_be_matched");
                w.run(op, w.categorize_payload(twin, "5000")).await;
                assert_eq!(journals().await, before + 1);
            }
        }
    }
    // The person may say it is a separate payment.
    w.run(
        "purchases.expense.record",
        w.expense_payload(w.bank_a, 77_77),
    )
    .await;
    let line = w.line(w.bank_a, w.today, 77_77, false).await;
    let before = journals().await;
    let mut separate = w.categorize_payload(line, "5000");
    separate["confirm_separate_entry"] = json!(true);
    w.run(op, separate).await;
    assert_eq!(journals().await, before + 1);
    w.finish().await;
}

/// A bill the bill flow would send to a second person is not made in one step.
/// Validates: Requirements 3.3
#[tokio::test(flavor = "multi_thread")]
async fn a_second_bill_approver_means_no_one_step_bill() {
    let Some(w) = world().await else { return };
    let other = Uuid::new_v4();
    let scopes = OWNER_SCOPES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    w.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{other}','{other}@layout.test','!external-auth','',''); \
             INSERT INTO global_catalog.entity_memberships (entity_id,user_id,role,granted_scopes) \
             VALUES ('{}','{other}','FINANCE_MANAGER',ARRAY[{scopes}]::text[])",
            w.entity
        ))
        .await
        .expect("second approver");

    let line = w.line(w.bank_a, w.today, 3_300, false).await;
    let mut expense = w.expense_payload(w.bank_a, 3_300);
    expense["vendor_party_id"] = json!(w.vendor);
    let mut filed = w.categorize_payload(line, "5000");
    filed["party_id"] = json!(w.vendor);
    for (op, payload) in [
        ("purchases.expense.record", expense),
        ("banking.line.categorize", filed),
    ] {
        let key = format!("second-{}", w.next());
        let (status, body) = w.command_as(&w.token, op, &key, payload).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "APPROVAL_REQUIRED");
        assert_eq!(body["error"]["reason"], "bill_needs_second_person");
        assert_eq!(body["error"]["next_action"], "enter it as a bill instead");
    }
    assert_eq!(w.count("SELECT 1 FROM commercial_headers_v2").await, 0);
    assert_eq!(w.count("SELECT 1 FROM book_journals").await, 0);
    // Without a vendor no bill is made, so no bill approval applies.
    w.run("purchases.expense.record", w.expense_payload(w.bank_a, 100))
        .await;
    w.finish().await;
}

/// Every paged list the new screens lean on shows each row exactly once,
/// however small the page.
#[tokio::test(flavor = "multi_thread")]
async fn small_pages_show_every_row_once() {
    let Some(w) = world().await else { return };
    let (entity, book, command) = (w.entity, w.book, Uuid::new_v4());
    let import = w.imports[&w.bank_a];
    let account = w.accounts["5000"];
    for n in 0..5u32 {
        // Inserted against the sort order, so an unordered page would show.
        let back = 9 - n;
        w.draft(docs::DocumentKind::Invoice, 100 + i64::from(n), w.today)
            .await;
        w.exec(&format!(
            "INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label) \
             VALUES ('{}','{entity}','SKU-{back}','Item'); \
             INSERT INTO bank_import_rows (staged_row_id, import_id, entity_id, bank_account_id, \
               row_index, source_row_key, raw, status) \
             VALUES ('{}','{import}','{entity}','{}',{back},'{:064x}','{{}}','MALFORMED'); \
             INSERT INTO expense_claims (claim_id, entity_id, employee_party_id, book_id, \
               claim_reference, claim_ref_norm, report_date, received_channel, currency, \
               line_count, personal_total, created_command_id) \
             VALUES ('{}','{entity}','{}','{book}','C-{n}','C-{n}','{}','API','INR',1,1,'{command}'); \
             INSERT INTO inv_items (item_id, entity_id, sku, name, base_uom, stock_policy, \
               inventory_account_id, cogs_account_id, adjustment_account_id, created_command_id) \
             VALUES ('{}','{entity}','STK-{back}','Stock','EA','NON_NEGATIVE', \
               '{account}','{account}','{account}','{command}'); \
             INSERT INTO proj_projects (project_id, entity_id, code, name, currency, \
               created_command_id) \
             VALUES ('{}','{entity}','P-{back}','Project','INR','{command}'); \
             INSERT INTO chart_of_accounts (id, account_number, account_name, account_type, \
               current_balance, is_active) \
             VALUES ('{}','09{back}0','Extra {back}','EXPENSE',0,true)",
            Uuid::new_v4(),
            Uuid::new_v4(),
            w.bank_a,
            n,
            Uuid::new_v4(),
            w.vendor,
            w.today,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        ))
        .await;
    }
    for (path, key, rows) in [
        ("commercial/list_headers".to_string(), "header_id", 5),
        ("commercial/list_with_status".to_string(), "header_id", 5),
        (
            "commercial/list_catalog_items".to_string(),
            "catalog_item_id",
            5,
        ),
        (
            format!("banking/list_staged_rows?import_id={import}"),
            "row_index",
            5,
        ),
        ("expenses/list_claims".to_string(), "claim_id", 5),
        ("inventory/list_items".to_string(), "item_id", 5),
        ("projects/list_projects".to_string(), "project_id", 5),
        ("core/search_accounts".to_string(), "id", 16),
    ] {
        let ids = |items: Vec<Value>| -> Vec<String> {
            items.iter().map(|r| r[key].to_string()).collect()
        };
        let whole = ids(w.all(&path, 200).await);
        assert_eq!(whole.len(), rows, "{path}");
        assert_eq!(ids(w.all(&path, 2).await), whole, "{path}");
    }
    w.finish().await;
}
