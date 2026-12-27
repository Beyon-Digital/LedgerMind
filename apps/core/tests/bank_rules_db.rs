//! Database-backed proofs for bank rules and for MT940 / CAMT.053 import
//! (specs `.kiro/specs/bank-rules/` and `.kiro/specs/bank-statement-formats/`):
//! both formats end to end through the import worker, properties 3 to 6 of the
//! rules, and the authority, refusal and auto-apply examples.
//!
//! Runs against ANY reachable Postgres, like `workspace_defaults_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test bank_rules_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::NaiveDate;
use core_lib::config::{DbTarget, Settings};
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{
    resolve_worker, RequestSelection, ResolvedExecutionContext,
};
use core_lib::finance::banking::rules::{self, Direction, RuleDraft, TextOp};
use core_lib::finance::banking::{run_imports_once, ImportRun};
use core_lib::finance::identity::{self, OrganizationTarget, ProvisionCompanyRequest};
use core_lib::finance::jobs::{self, ClaimSpec};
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

const SECRET: &str = "bank-rules-test-secret";
const CASES: u32 = 100;
const MT940: &[u8] = include_bytes!("fixtures/banking/statement.mt940");
const CAMT053: &[u8] = include_bytes!("fixtures/banking/statement.camt053.xml");

// ---------------------------------------------------------------------------
// harness: one scratch database with two workspaces
// ---------------------------------------------------------------------------

struct Books {
    tenant: Uuid,
    entity: Uuid,
    book: Uuid,
    owner: Uuid,
    token: String,
    /// `bank` and `euro_bank` are ledger accounts of the two bank accounts.
    accounts: HashMap<&'static str, Uuid>,
    bank: Uuid,
    euro_bank: Uuid,
    /// A committed import the seeded lines hang on.
    import: Uuid,
}

struct World {
    admin: DatabaseConnection,
    name: String,
    registry: Arc<DbRegistry>,
    router: axum::Router,
    seq: AtomicU32,
    a: Books,
    b: Books,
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
        eprintln!("bank_rules_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
    let name = format!("lm_br_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
    let a = books(&registry, "Aster Studio").await;
    let b = books(&registry, "Birch Traders").await;
    let router = core_lib::app_router_with(Some(registry.clone()));
    Some(World {
        admin,
        name,
        registry,
        router,
        seq: AtomicU32::new(1),
        a,
        b,
    })
}

/// A provisioned INR workspace with a rupee and a euro bank account.
async fn books(registry: &Arc<DbRegistry>, label: &str) -> Books {
    let owner = Uuid::new_v4();
    let operation = identity::provision_company(
        registry,
        owner,
        "https://issuer.test",
        &format!("company-{}", owner.simple()),
        &ProvisionCompanyRequest {
            organization: OrganizationTarget::New { name: label.into() },
            entity_display_name: label.into(),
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
    let mut books = Books {
        tenant,
        entity,
        book: Uuid::nil(),
        owner,
        token: token(owner, tenant),
        accounts: HashMap::new(),
        bank: Uuid::new_v4(),
        euro_bank: Uuid::new_v4(),
        import: Uuid::new_v4(),
    };
    books.book = id(&sql(
        registry,
        &books,
        "SELECT primary_book_id FROM legal_entity_profile",
    )
    .await[0]["primary_book_id"]);
    let mut script = String::new();
    for (key, number, kind) in [
        ("bank", "1991", "ASSET"),
        ("euro_bank", "1992", "ASSET"),
        ("fees", "6991", "EXPENSE"),
        ("rent", "6992", "EXPENSE"),
        ("phone", "6993", "EXPENSE"),
        ("income", "4991", "REVENUE"),
    ] {
        let account = Uuid::new_v4();
        script.push_str(&format!(
            "INSERT INTO chart_of_accounts \
             (id, account_number, account_name, account_type, current_balance, is_active) \
             VALUES ('{account}','{number}','Test {key}','{kind}',0,true);"
        ));
        books.accounts.insert(key, account);
    }
    let command = Uuid::new_v4();
    for (bank, key, currency) in [
        (books.bank, "bank", "INR"),
        (books.euro_bank, "euro_bank", "EUR"),
    ] {
        script.push_str(&format!(
            "INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, display_name, \
             currency, external_ref_masked, connector, posting_role, ledger_account_id, status, \
             opened_command_id, opened_by_kind, opened_by_id) \
             VALUES ('{bank}','{entity}','{key}','Test {key}','{currency}','xxxx','MANUAL', \
             'LEDGER','{}','ACTIVE','{command}','USER','{owner}');",
            books.accounts[key]
        ));
    }
    script.push_str(&format!(
        "INSERT INTO bank_imports (import_id, entity_id, bank_account_id, source_kind, \
         source_name, source_sha256, content, content_bytes, parser_name, parser_version, \
         mapping, status, staged_command_id, staged_by_kind, staged_by_id, committed_at) \
         VALUES ('{0}','{entity}','{1}','CSV','seed','{2:064x}','\\x00',1,'csv',1,'{{}}', \
         'COMMITTED','{command}','USER','{owner}',NOW());",
        books.import,
        books.bank,
        books.import.as_u128()
    ));
    exec(registry, &books, &script).await;
    books
}

async fn scoped(registry: &DbRegistry, books: &Books) -> sea_orm::DatabaseTransaction {
    let tx = registry.tenant_pool.begin().await.unwrap();
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        schema_name(books.tenant)
    ))
    .await
    .unwrap();
    tx
}

async fn sql(registry: &DbRegistry, books: &Books, query: &str) -> Vec<Value> {
    let tx = scoped(registry, books).await;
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

async fn exec(registry: &DbRegistry, books: &Books, script: &str) {
    let tx = scoped(registry, books).await;
    tx.execute_unprepared(script)
        .await
        .unwrap_or_else(|e| panic!("{script}: {e}"));
    tx.commit().await.unwrap();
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

    async fn sql(&self, books: &Books, query: &str) -> Vec<Value> {
        sql(&self.registry, books, query).await
    }

    async fn count(&self, books: &Books, from: &str) -> i64 {
        self.sql(books, &format!("SELECT COUNT(*) AS n FROM {from}"))
            .await[0]["n"]
            .as_i64()
            .unwrap()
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

    async fn read_as(&self, books: &Books, token: &str, path: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .uri(format!("/api/v2/finance/reads/{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("x-entity-id", books.entity.to_string())
            .header("x-book-id", books.book.to_string())
            .body(Body::empty())
            .unwrap();
        self.request(request).await
    }

    async fn read(&self, books: &Books, path: &str) -> Value {
        let (status, body) = self.read_as(books, &books.token, path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    async fn items(&self, books: &Books, path: &str) -> Vec<Value> {
        self.read(books, path).await["items"]
            .as_array()
            .expect("items")
            .clone()
    }

    async fn command_as(
        &self,
        books: &Books,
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
            .header("x-entity-id", books.entity.to_string())
            .header("x-book-id", books.book.to_string())
            .body(Body::from(
                json!({"idempotency_key": key, "payload": payload}).to_string(),
            ))
            .unwrap();
        self.request(request).await
    }

    async fn try_run(&self, books: &Books, op: &str, payload: Value) -> (StatusCode, Value) {
        let key = format!("{op}-{}", self.next());
        self.command_as(books, &books.token, op, &key, payload)
            .await
    }

    /// The result of a command that must succeed.
    async fn run(&self, books: &Books, op: &str, payload: Value) -> Value {
        let (status, body) = self.try_run(books, op, payload).await;
        assert_eq!(status, StatusCode::OK, "{op}: {body}");
        assert_eq!(body["state"], "SUCCEEDED", "{op}: {body}");
        body["receipt"]["result"].clone()
    }

    /// The body of a command that must be refused.
    async fn refused(&self, books: &Books, op: &str, payload: Value) -> String {
        let (status, body) = self.try_run(books, op, payload).await;
        assert!(status.is_client_error(), "{op}: {status} {body}");
        body.to_string()
    }

    /// Text no other case uses.
    fn word(&self) -> String {
        format!("word{:06}", self.next())
    }

    fn rule(&self, books: &Books, word: &str, account: &str) -> Value {
        json!({
            "name": format!("Rule {} {word}", self.next()), "direction": "OUT",
            "text_op": "CONTAINS", "text_value": word, "account_id": books.accounts[account],
        })
    }

    async fn save(&self, books: &Books, rule: Value) -> Value {
        self.run(books, "banking.rule.upsert", rule).await
    }

    /// Stop the rules of a finished case, so a run stays under the cap.
    async fn retire(&self, books: &Books) {
        for rule in self.items(books, "banking/list_rules?status=ACTIVE").await {
            self.run(
                books,
                "banking.rule.archive",
                json!({"rule_id": rule["rule_id"], "expected_version": rule["row_version"]}),
            )
            .await;
        }
    }

    /// A committed money-out line awaiting review, dated today.
    async fn line(&self, books: &Books, cents: i64, text: &str) -> Uuid {
        let (line, row) = (Uuid::new_v4(), Uuid::new_v4());
        let (import, entity, bank) = (books.import, books.entity, books.bank);
        let index = self.next();
        let today = chrono::Utc::now().date_naive();
        exec(
            &self.registry,
            books,
            &format!(
                "INSERT INTO bank_import_rows (staged_row_id, import_id, entity_id, \
                 bank_account_id, row_index, source_row_key, raw, status) \
                 VALUES ('{row}','{import}','{entity}','{bank}',{index},'{:064x}','{{}}','COMMITTED'); \
                 INSERT INTO bank_statement_lines (bank_line_id, import_id, staged_row_id, \
                 entity_id, bank_account_id, source_row_key, line_fingerprint, booking_date, \
                 amount, currency, direction, description, raw, commit_command_id) \
                 VALUES ('{line}','{import}','{row}','{entity}','{bank}','{:064x}','{:064x}', \
                 '{today}',{},'INR','DEBIT','{text}','{{}}','{}')",
                row.as_u128(),
                line.as_u128(),
                line.as_u128(),
                money(cents),
                Uuid::new_v4(),
            ),
        )
        .await;
        line
    }

    async fn status(&self, books: &Books, line: Uuid) -> String {
        self.sql(
            books,
            &format!("SELECT recon_status FROM bank_statement_lines WHERE bank_line_id = '{line}'"),
        )
        .await[0]["recon_status"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn apply_payload(&self, books: &Books, pairs: &[(Uuid, &Value)]) -> Value {
        json!({
            "book_id": books.book,
            "lines": pairs.iter().map(|(line, rule)| json!({
                "bank_line_id": line, "rule_id": rule,
            })).collect::<Vec<_>>(),
        })
    }

    /// Everything a preview could wrongly change, as one digest.
    async fn fingerprint(&self, books: &Books) -> Value {
        let mut parts = Vec::new();
        for table in [
            "bank_rules",
            "bank_statement_lines",
            "bank_import_rows",
            "book_journals",
            "book_journal_lines",
            "command_receipts",
            "command_effects",
            "work_items",
            "jobs",
        ] {
            parts.push(format!(
                "(SELECT md5(COALESCE(string_agg(t::text, '|' ORDER BY t::text), '')) \
                 FROM {table} t) AS {table}"
            ));
        }
        self.sql(books, &format!("SELECT {}", parts.join(", ")))
            .await[0]
            .clone()
    }

    /// The accounts a journal debits.
    async fn debits(&self, books: &Books, journal: &Value) -> Vec<Uuid> {
        self.sql(
            books,
            &format!(
                "SELECT account_id FROM book_journal_lines \
                 WHERE journal_id = '{}' AND debit_amount > 0",
                journal.as_str().unwrap()
            ),
        )
        .await
        .iter()
        .map(|r| id(&r["account_id"]))
        .collect()
    }

    // --- importing ---------------------------------------------------------

    /// The import worker as production runs it: a service principal enrolled as
    /// DATA_ENTRY, which may not post a journal.
    async fn worker(&self, books: &Books) -> ResolvedExecutionContext {
        let scopes: Vec<String> = OWNER_SCOPES.iter().map(|s| s.to_string()).collect();
        let principal = identity::register_service_principal(
            &self.registry,
            books.owner,
            books.entity,
            "Import worker",
            &scopes,
            "store:bank-rules-worker",
            None,
        )
        .await
        .expect("service principal");
        let ctx = resolve_worker(
            &self.registry,
            principal.id,
            books.tenant,
            &RequestSelection {
                entity_id: Some(books.entity),
                book_id: None,
                correlation_id: Some("bank-rules-db".into()),
                causation_id: None,
            },
        )
        .await
        .expect("worker context");
        assert!(!ctx.has_capability("journal:post"));
        ctx
    }

    async fn stage(&self, books: &Books, bank: Uuid, kind: &str, parser: &str, content: &[u8]) {
        self.run(
            books,
            "banking.import.stage",
            json!({
                "bank_account_id": bank, "source_kind": kind,
                "source_name": format!("statement-{}", self.next()), "content": content,
                "parser_name": parser, "parser_version": 1, "mapping": {},
            }),
        )
        .await;
    }

    async fn work(&self, worker: &ResolvedExecutionContext) -> Vec<ImportRun> {
        run_imports_once(
            &self.registry,
            worker,
            &ClaimSpec {
                worker: "bank-rules-db".into(),
                limit: 10,
                lease_ms: 60_000,
                max_inflight: 10,
            },
        )
        .await
        .expect("import pass")
    }

    /// Stage a file and let the worker import it.
    async fn import(
        &self,
        books: &Books,
        worker: &ResolvedExecutionContext,
        bank: Uuid,
        (kind, parser): (&str, &str),
        content: &[u8],
    ) -> Uuid {
        self.stage(books, bank, kind, parser, content).await;
        let runs = self.work(worker).await;
        assert_eq!(runs.len(), 1);
        assert!(runs[0].succeeded, "{:?}", runs[0]);
        id(&self
            .sql(
                books,
                "SELECT import_id FROM bank_imports ORDER BY staged_at DESC LIMIT 1",
            )
            .await[0]["import_id"])
    }

    /// What the import read says its rules posted.
    async fn posted_by_rules(&self, books: &Books, import: Uuid) -> i64 {
        self.read(books, &format!("banking/get_import?import_id={import}"))
            .await["posted_by_rules"]
            .as_i64()
            .expect("a count")
    }

    /// Every sort of a list pages without gaps or repeats, in the order one
    /// large page has.
    async fn sorts_hold(&self, books: &Books, path: &str, key: &str, sorts: &[&str], rows: usize) {
        for sort in sorts {
            for direction in ["asc", "desc"] {
                let order = format!("{path}?sort={sort}&direction={direction}");
                let whole: Vec<Value> = self
                    .items(books, &format!("{order}&limit=100"))
                    .await
                    .iter()
                    .map(|i| {
                        assert!(i.get("sort_key").is_none(), "{i}");
                        i[key].clone()
                    })
                    .collect();
                assert_eq!(whole.len(), rows, "{order}");
                let (mut walked, mut cursor) = (Vec::new(), None::<String>);
                loop {
                    let next = cursor.map(|c| format!("&cursor={c}")).unwrap_or_default();
                    let page = self.read(books, &format!("{order}&limit=4{next}")).await;
                    walked.extend(
                        page["items"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|i| i[key].clone()),
                    );
                    match page["next_cursor"].as_str() {
                        Some(c) => cursor = Some(c.to_string()),
                        None => break,
                    }
                }
                assert_eq!(walked, whole, "{order}");
            }
        }
    }

    /// Someone on the workspace with `role`.
    async fn member(&self, books: &Books, role: &str) -> (Uuid, String) {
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
                 VALUES ('{user}','{user}@rules.test','!external-auth','',''); \
                 INSERT INTO global_catalog.entity_memberships \
                 (entity_id,user_id,role,granted_scopes) \
                 VALUES ('{}','{user}','{role}',ARRAY[{scopes}]::text[])",
                books.entity
            ))
            .await
            .expect("member");
        (user, token(user, books.tenant))
    }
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

/// Property 3: a preview never writes. The rules, lines, journals, receipts,
/// work items and jobs are the same after any number of previews and
/// review-queue reads as before.
///
/// Validates: Requirements 4.2
#[test]
fn property_3_a_preview_never_writes() {
    let strategy = (
        prop::collection::vec((1i64..90_000, any::<bool>()), 1..4),
        prop::collection::vec(1i32..5, 1..4),
        1usize..4,
        any::<bool>(),
    );
    property(strategy, |w, (lines, priorities, times, candidate)| {
        Box::pin(async move {
            let word = w.word();
            let mut matched = 0;
            for (cents, matches) in &lines {
                let text = if *matches { word.as_str() } else { "other" };
                w.line(&w.a, *cents, text).await;
                matched += usize::from(*matches);
            }
            let mut saved = Value::Null;
            for priority in priorities {
                let mut rule = w.rule(&w.a, &word, "fees");
                rule["priority"] = json!(priority);
                saved = w.save(&w.a, rule).await;
            }
            let mut path = format!(
                "banking/preview_rules?limit=200&rule_id={}",
                saved["rule_id"].as_str().unwrap()
            );
            if candidate {
                let draft = w.rule(&w.a, &word, "rent").to_string();
                path.push_str(&format!("&candidate={}", urlencode(&draft)));
            }
            let before = w.fingerprint(&w.a).await;
            for _ in 0..times {
                let shown = w.items(&w.a, &path).await;
                assert_eq!(shown.len(), matched, "{path}");
                w.read(&w.a, "banking/review_queue?limit=200").await;
                w.read(&w.a, "banking/list_rules").await;
            }
            assert_eq!(w.fingerprint(&w.a).await, before);
            w.retire(&w.a).await;
            // Keep the queue inside one page for the next case.
            exec(
                &w.registry,
                &w.a,
                "UPDATE bank_statement_lines SET recon_status = 'IGNORED', \
                 row_version = row_version + 1 WHERE recon_status = 'QUEUED'",
            )
            .await;
        })
    });
}

fn urlencode(text: &str) -> String {
    text.bytes().map(|b| format!("%{b:02X}")).collect()
}

/// Property 4: applying a set twice changes nothing the second time, whether
/// the request is retried with its key or sent again under a new one.
///
/// Validates: Requirements 5.1, 5.5
#[test]
fn property_4_applying_twice_changes_nothing_the_second_time() {
    let strategy = (
        prop::collection::vec(1i64..90_000, 1..5),
        any::<bool>(),
        1usize..5,
    );
    property(strategy, |w, (amounts, same_key, resent)| {
        Box::pin(async move {
            let word = w.word();
            let rule = w.save(&w.a, w.rule(&w.a, &word, "fees")).await;
            let mut lines = Vec::new();
            for cents in &amounts {
                lines.push(w.line(&w.a, *cents, &format!("Paid {word}")).await);
            }
            let pairs: Vec<_> = lines.iter().map(|l| (*l, &rule["rule_id"])).collect();
            let op = "banking.rule.apply";
            let journals = w.count(&w.a, "book_journals").await;
            let key = format!("apply-{}", w.next());
            let payload = w.apply_payload(&w.a, &pairs);
            let (status, first) = w
                .command_as(&w.a, &w.a.token, op, &key, payload.clone())
                .await;
            assert_eq!(status, StatusCode::OK, "{first}");
            let report = &first["receipt"]["result"];
            assert_eq!(report["categorised"], json!(lines.len()), "{first}");
            let after = w.count(&w.a, "book_journals").await;
            assert_eq!(after, journals + lines.len() as i64);
            let settled = w
                .sql(
                    &w.a,
                    "SELECT bank_line_id, recon_status, row_version FROM bank_statement_lines \
                     ORDER BY 1",
                )
                .await;

            let (key, payload) = if same_key {
                (key, payload)
            } else {
                // Any part of the set, under a new key.
                let part = &pairs[..resent.min(pairs.len())];
                (format!("{key}-again"), w.apply_payload(&w.a, part))
            };
            let (status, second) = w.command_as(&w.a, &w.a.token, op, &key, payload).await;
            assert_eq!(status, StatusCode::OK, "{second}");
            assert_eq!(second["replayed"], json!(same_key));
            let again = &second["receipt"]["result"];
            if same_key {
                assert_eq!(again, report);
            } else {
                assert_eq!(again["categorised"], 0, "{second}");
                assert_eq!(again["refused"], 0, "{second}");
                for line in again["lines"].as_array().unwrap() {
                    assert_eq!(line["outcome"], "ALREADY_CATEGORISED");
                    assert!(line["journal_id"].is_string());
                }
            }
            assert_eq!(w.count(&w.a, "book_journals").await, after);
            assert_eq!(
                w.sql(
                    &w.a,
                    "SELECT bank_line_id, recon_status, row_version FROM bank_statement_lines \
                     ORDER BY 1",
                )
                .await,
                settled
            );
            w.retire(&w.a).await;
        })
    });
}

/// Property 5: a line several rules match is categorised by the one first in
/// priority order only; naming another is refused and posts nothing.
///
/// Validates: Requirements 2.4, 5.2
#[test]
fn property_5_only_the_first_rule_categorises_a_line() {
    // Few priorities, so ties are common; a tie goes to the older rule.
    let strategy = (1i64..90_000, prop::collection::vec(1i32..4, 2..5));
    property(strategy, |w, (cents, priorities)| {
        Box::pin(async move {
            let word = w.word();
            let targets = ["fees", "rent", "phone"];
            let mut saved = Vec::new();
            for (i, priority) in priorities.iter().enumerate() {
                let mut rule = w.rule(&w.a, &word, targets[i % targets.len()]);
                rule["priority"] = json!(priority);
                saved.push(w.save(&w.a, rule).await);
            }
            let first = (0..priorities.len())
                .min_by_key(|i| (priorities[*i], *i))
                .unwrap();
            let line = w.line(&w.a, cents, &word).await;

            let shown = w.items(&w.a, "banking/preview_rules?limit=200").await;
            let item = shown
                .iter()
                .find(|i| id(&i["bank_line_id"]) == line)
                .expect("the line is matched");
            assert_eq!(item["winner"]["rule_id"], saved[first]["rule_id"]);
            let matches = item["matches"].as_array().unwrap();
            assert_eq!(matches.len(), priorities.len());
            for m in matches {
                assert_eq!(m["wins"], json!(m["rule_id"] == saved[first]["rule_id"]));
            }

            let journals = w.count(&w.a, "book_journals").await;
            for (i, rule) in saved.iter().enumerate().filter(|(i, _)| *i != first) {
                let payload = w.apply_payload(&w.a, &[(line, &rule["rule_id"])]);
                let result = w.run(&w.a, "banking.rule.apply", payload).await;
                assert_eq!(result["refused"], 1, "rule {i}: {result}");
                assert!(result["lines"][0]["reason"]
                    .as_str()
                    .unwrap()
                    .starts_with("rule_no_longer_wins:"));
            }
            assert_eq!(w.count(&w.a, "book_journals").await, journals);
            assert_eq!(w.status(&w.a, line).await, "QUEUED");

            let payload = w.apply_payload(&w.a, &[(line, &saved[first]["rule_id"])]);
            let result = w.run(&w.a, "banking.rule.apply", payload).await;
            assert_eq!(result["categorised"], 1, "{result}");
            assert_eq!(w.count(&w.a, "book_journals").await, journals + 1);
            assert_eq!(
                w.debits(&w.a, &result["lines"][0]["journal_id"]).await,
                vec![w.a.accounts[targets[first % targets.len()]]]
            );
            w.retire(&w.a).await;
        })
    });
}

/// Property 6: a rule in one workspace never matches another's lines. Neither
/// reads nor applies reach across, even when the text is the same and the
/// other workspace's line id is known.
///
/// Validates: Requirements 8.1
#[test]
fn property_6_rules_never_cross_workspaces() {
    let strategy = (1i64..90_000, any::<bool>(), any::<bool>());
    property(strategy, |w, (cents, a_acts, both_have_rules)| {
        Box::pin(async move {
            let (mine, theirs) = if a_acts { (&w.a, &w.b) } else { (&w.b, &w.a) };
            let word = w.word();
            let rule = w.save(mine, w.rule(mine, &word, "fees")).await;
            if both_have_rules {
                w.save(theirs, w.rule(theirs, &word, "rent")).await;
            }
            let my_line = w.line(mine, cents, &word).await;
            let their_line = w.line(theirs, cents, &word).await;

            let shown = w
                .items(mine, "banking/preview_rules?limit=200")
                .await
                .iter()
                .map(|i| id(&i["bank_line_id"]))
                .collect::<Vec<_>>();
            assert!(shown.contains(&my_line) && !shown.contains(&their_line));
            let queue = w.items(theirs, "banking/review_queue?limit=200").await;
            let item = queue
                .iter()
                .find(|i| id(&i["bank_line_id"]) == their_line)
                .unwrap();
            assert_ne!(item["rule_suggestion"]["rule_id"], rule["rule_id"]);
            assert_eq!(item["rule_suggestion"].is_null(), !both_have_rules);

            let journals = w.count(theirs, "book_journals").await;
            let payload = w.apply_payload(
                mine,
                &[(their_line, &rule["rule_id"]), (my_line, &rule["rule_id"])],
            );
            let result = w.run(mine, "banking.rule.apply", payload).await;
            assert_eq!(result["lines"][0]["reason"], "line_not_found", "{result}");
            assert_eq!(result["lines"][1]["outcome"], "CATEGORISED", "{result}");
            assert_eq!(w.status(theirs, their_line).await, "QUEUED");
            assert_eq!(w.count(theirs, "book_journals").await, journals);
            // Their rules are not mine to change.
            let reason = w
                .refused(
                    theirs,
                    "banking.rule.archive",
                    json!({"rule_id": rule["rule_id"], "expected_version": 1}),
                )
                .await;
            assert!(reason.contains("NOT_FOUND"), "{reason}");

            w.retire(mine).await;
            w.retire(theirs).await;
            exec(
                &w.registry,
                theirs,
                "UPDATE bank_statement_lines SET recon_status = 'IGNORED', \
                 row_version = row_version + 1 WHERE recon_status = 'QUEUED'",
            )
            .await;
        })
    });
}

// ---------------------------------------------------------------------------
// examples: importing
// ---------------------------------------------------------------------------

/// A file a person is checking waits for that person: the worker leaves it
/// alone until they commit it, and takes it only once it is staged again
/// without the check.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_being_checked_is_committed_only_by_the_person() {
    let Some(w) = world().await else { return };
    let books = &w.a;
    let worker = w.worker(books).await;
    let stage = |content: Vec<u8>, name: &'static str, review: bool| {
        json!({
            "bank_account_id": books.euro_bank, "source_kind": "MT940",
            "source_name": name, "content": content,
            "parser_name": "mt940", "parser_version": 1, "mapping": {},
            "review": review,
        })
    };
    let lines = "bank_statement_lines l JOIN bank_imports i USING (import_id) \
                 WHERE i.source_kind = 'MT940'";

    let staged = w
        .run(
            books,
            "banking.import.stage",
            stage(MT940.to_vec(), "checked", true),
        )
        .await;
    let import = json!({ "import_id": staged["import_id"] });
    assert!(w.work(&worker).await.is_empty(), "nothing is queued");
    w.run(books, "banking.import.parse", import.clone()).await;
    assert!(w.work(&worker).await.is_empty(), "nor once it is read");
    assert_eq!(w.count(books, lines).await, 0, "nothing is in the books");

    let done = w.run(books, "banking.import.commit", import).await;
    assert_eq!(done["committed"], 6, "{done}");
    assert_eq!(done["deduplicated"], 0, "{done}");
    assert_eq!(w.count(books, lines).await, 6);

    // Checked and left: only staging it again without the check takes it in.
    let mut other = MT940.to_vec();
    other.extend_from_slice(b"\n");
    w.run(
        books,
        "banking.import.stage",
        stage(other.clone(), "left", true),
    )
    .await;
    assert!(w.work(&worker).await.is_empty());
    w.run(books, "banking.import.stage", stage(other, "left", false))
        .await;
    let runs = w.work(&worker).await;
    assert_eq!(runs.len(), 1);
    assert!(runs[0].succeeded, "{:?}", runs[0]);
    assert_eq!(w.count(books, lines).await, 6, "the same six lines");
    w.finish().await;
}

/// The platform's worker, serving one workspace only.
fn host_config(books: &Books, worker: &ResolvedExecutionContext) -> jobs::host::HostConfig {
    jobs::host::HostConfig {
        worker_id: "bank-rules-db-host".into(),
        principal: worker.principal().id(),
        poll_ms: 50,
        claim: ClaimSpec {
            worker: "bank-rules-db-host".into(),
            limit: 8,
            lease_ms: 60_000,
            max_inflight: 8,
        },
        heartbeat_ms: 1_000,
        tenant_refresh_ms: 1_000,
        tenant_allowlist: Some(vec![books.tenant]),
        schema_epoch: jobs::host::WORKER_SCHEMA_EPOCH,
    }
}

/// The daily scans run once for each of the workspace's days, not UTC's: the
/// workspace is put in a zone where it is another day at this very moment.
#[tokio::test(flavor = "multi_thread")]
async fn the_daily_scans_run_on_the_workspaces_day() {
    use chrono::Timelike;
    let Some(w) = world().await else { return };
    // 12 hours behind until 11:00 UTC, 14 ahead after it.
    let zone = if chrono::Utc::now().hour() < 11 {
        "Etc/GMT+12"
    } else {
        "Pacific/Kiritimati"
    };
    exec(
        &w.registry,
        &w.a,
        &format!("UPDATE legal_entity_profile SET accounting_timezone = '{zone}'"),
    )
    .await;
    let day = || async {
        let now = format!("SELECT (NOW() AT TIME ZONE '{zone}')::date::text AS d");
        w.sql(&w.a, &now).await[0]["d"]
            .as_str()
            .expect("a day")
            .to_string()
    };
    let worker = w.worker(&w.a).await;
    let host = jobs::standard_host(w.registry.clone(), host_config(&w.a, &worker), &[]);
    let early = day().await;
    let pass = host.run_pass().await.expect("a pass");
    let late = day().await;
    for scan in ["revenue-scan", "recurring-scan"] {
        let prefix = format!("worker:{scan}:{}:", w.a.entity);
        let keys = w
            .sql(
                &w.a,
                &format!(
                    "SELECT idempotency_key AS k FROM command_receipts \
                     WHERE idempotency_key LIKE '{prefix}%'"
                ),
            )
            .await;
        assert_eq!(keys.len(), 1, "{scan}: {keys:?} after {pass:?}");
        let ran = keys[0]["k"].as_str().unwrap().trim_start_matches(&prefix);
        assert!(
            ran == early || ran == late,
            "{scan} ran for {ran}; in {zone} it is {early}"
        );
    }
    w.finish().await;
}

/// The first day of the workspace's fiscal year, and today (its zone is UTC).
async fn year_start_and_today(w: &World, books: &Books) -> (NaiveDate, NaiveDate) {
    let row = w
        .sql(
            books,
            "SELECT MIN(start_date)::text AS first FROM fiscal_periods \
             WHERE state = 'OPEN' AND start_date <= CURRENT_DATE",
        )
        .await;
    let first = row[0]["first"].as_str().expect("an open period");
    (first.parse().unwrap(), chrono::Utc::now().date_naive())
}

/// An active contract for 1,000: 600 billed and earned on `due`, and 400 billed
/// and earned after today.
async fn active_contract(w: &World, books: &Books, due: NaiveDate, today: NaiveDate) -> Value {
    exec(
        &w.registry,
        books,
        &format!(
            "INSERT INTO chart_of_accounts \
             (id, account_number, account_name, account_type, current_balance, is_active) \
             VALUES ('{}','2991','Test deferred','LIABILITY',0,true)",
            Uuid::new_v4()
        ),
    )
    .await;
    let on = |date: NaiveDate, days: i64| (date + chrono::Duration::days(days)).to_string();
    let made = w
        .run(
            books,
            "revenue.contract.create",
            json!({
                "code": "SUPPORT", "currency": "INR",
                "recognition_profile": "STRAIGHT_LINE_MONTHLY",
                "transaction_price": "1000.0000",
                "obligations": [
                    {"obligation_key": "setup", "description": "Setup",
                     "allocated_price": "600.0000",
                     "service_start": on(due, 0), "service_end": on(due, 1)},
                    {"obligation_key": "support", "description": "Support",
                     "allocated_price": "400.0000",
                     "service_start": on(today, 3), "service_end": on(today, 4)},
                ],
                "billing_schedule": [
                    {"billing_date": on(due, 0), "amount": "600.0000"},
                    {"billing_date": on(today, 3), "amount": "400.0000"},
                ],
                "deferral_account_number": "2991",
                "revenue_account_number": "4991",
                "billing_account_number": "1991",
                "source_refs": [],
            }),
        )
        .await;
    let contract = json!({"contract_id": made["contract_id"]});
    w.run(books, "revenue.contract.activate", contract.clone())
        .await;
    contract
}

/// Passes until the scan has queued the due entries and the queue has run them.
/// The scan must never be refused.
async fn billing_passes(host: &jobs::host::WorkerHost) {
    for _ in 0..4 {
        let pass = host.run_pass().await.expect("a pass");
        let refused = pass
            .tenants
            .iter()
            .flat_map(|t| &t.lane_errors)
            .find(|e| e.contains("revenue.schedule.scan"));
        assert!(refused.is_none(), "{refused:?}");
    }
}

/// Activating a contract is what lets it post: the worker, which may neither
/// issue an invoice nor adjust a journal, catches up what is overdue on its own
/// date, once, and leaves what is not due yet.
#[tokio::test(flavor = "multi_thread")]
async fn an_active_contract_bills_and_earns_on_its_own() {
    let Some(w) = world().await else { return };
    let books = &w.a;
    let (due, today) = year_start_and_today(&w, books).await;
    let contract = active_contract(&w, books, due, today).await;
    let worker = w.worker(books).await;
    for capability in ["invoice:issue", "journal:adjust"] {
        assert!(!worker.has_capability(capability), "{capability}");
    }
    let host = jobs::standard_host(w.registry.clone(), host_config(books, &worker), &[]);
    billing_passes(&host).await;

    let position = w
        .run(books, "revenue.contract.position", contract.clone())
        .await;
    assert_eq!(position["billed_total"], "600.0000", "{position}");
    assert_eq!(position["recognized_total"], "600.0000", "{position}");
    assert_eq!(position["pending_billing_count"], 1, "{position}");
    assert_eq!(position["pending_recognition_count"], 1, "{position}");
    let journals = "book_journals WHERE description LIKE 'Contract %'";
    let dates = w
        .sql(
            books,
            &format!("SELECT accounting_date::text AS d FROM {journals}"),
        )
        .await;
    assert_eq!(dates.len(), 2, "{dates:?}");
    for row in &dates {
        assert_eq!(row["d"], due.to_string(), "posted on its own date");
    }

    billing_passes(&host).await;
    assert_eq!(w.count(books, journals).await, 2, "nothing posts twice");
    w.finish().await;
}

/// An entry of a closed month is refused, stays pending and is listed as failed
/// work for a person. It is not queued again.
#[tokio::test(flavor = "multi_thread")]
async fn a_contract_never_posts_into_a_closed_month() {
    let Some(w) = world().await else { return };
    let books = &w.a;
    let (due, today) = year_start_and_today(&w, books).await;
    let contract = active_contract(&w, books, due, today).await;
    exec(
        &w.registry,
        books,
        "UPDATE fiscal_periods SET state = 'CLOSED'",
    )
    .await;
    let worker = w.worker(books).await;
    let host = jobs::standard_host(w.registry.clone(), host_config(books, &worker), &[]);
    billing_passes(&host).await;

    let position = w.run(books, "revenue.contract.position", contract).await;
    assert_eq!(position["billed_total"], "0.0000", "{position}");
    assert_eq!(position["recognized_total"], "0.0000", "{position}");
    assert_eq!(position["pending_billing_count"], 2, "{position}");
    let posted = "book_journals WHERE description LIKE 'Contract %'";
    assert_eq!(w.count(books, posted).await, 0);
    let failed = w
        .sql(
            books,
            "SELECT j.state, j.last_error_code AS code, \
             d.dead_letter_id IS NOT NULL AND d.resolved_at IS NULL AS listed \
             FROM jobs j LEFT JOIN dead_letters d ON d.source_id = j.job_id \
             WHERE j.handler IN ('revenue.billing.execute','revenue.recognition.execute')",
        )
        .await;
    assert_eq!(failed.len(), 2, "{failed:?}");
    for job in &failed {
        assert_eq!(job["state"], "DEAD", "{job}");
        assert_eq!(job["code"], "PERIOD_CLOSED", "{job}");
        assert_eq!(job["listed"], true, "{job}");
    }
    w.finish().await;
}

/// Only the worker is let in on less: a person who may draft but not issue or
/// adjust cannot start contract billing.
#[tokio::test(flavor = "multi_thread")]
async fn a_clerk_cannot_start_contract_billing() {
    let Some(w) = world().await else { return };
    let books = &w.a;
    let (due, today) = year_start_and_today(&w, books).await;
    active_contract(&w, books, due, today).await;
    let (_, clerk) = w.member(books, "DATA_ENTRY").await;
    let op = "revenue.schedule.scan";
    for kind in ["BILLING", "RECOGNITION", "ALL"] {
        let payload = json!({"kind": kind, "as_of": today.to_string(), "enqueue": true});
        let (status, body) = w.command_as(books, &clerk, op, kind, payload).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{kind}: {body}");
    }
    let queued = "jobs WHERE handler LIKE 'revenue.%'";
    assert_eq!(w.count(books, queued).await, 0);
    w.finish().await;
}

/// The host rests between passes when there is nothing to do, and such a pass
/// writes nothing to the permanent audit log. The daily scans once replayed
/// their stored receipt on every pass: that counted as work, so the worker ran
/// without a pause, and each replay added an audit row.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_with_nothing_to_do_rests() {
    let Some(w) = world().await else { return };
    let worker = w.worker(&w.a).await;
    let host = jobs::standard_host(w.registry.clone(), host_config(&w.a, &worker), &[]);
    let scans = |pass: &jobs::host::HostPass| -> usize {
        let lanes = pass.tenants.iter().flat_map(|t| &t.lanes);
        lanes
            .filter(|(name, _)| name == "projects.recurring.scan")
            .map(|(_, report)| report.processed)
            .sum()
    };
    let first = host.run_pass().await.expect("first pass");
    assert_eq!(first.tenants.len(), 1);
    assert_eq!(scans(&first), 1, "the day's scan ran");
    let mut busy = 0;
    let mut pass = host.run_pass().await.expect("pass");
    while pass.did_work() && busy < 20 {
        busy += 1;
        pass = host.run_pass().await.expect("pass");
    }
    assert!(!pass.did_work(), "still busy after {busy} passes: {pass:?}");
    assert_eq!(scans(&pass), 0, "the day's scan is not repeated");
    let audit = "command_audit_events";
    let before = w.count(&w.a, audit).await;
    assert!(before > 0, "the first scans were recorded");
    for _ in 0..3 {
        let idle = host.run_pass().await.expect("idle pass");
        assert!(!idle.did_work(), "{idle:?}");
    }
    assert_eq!(
        w.count(&w.a, audit).await,
        before,
        "an idle pass left a row"
    );
    w.finish().await;
}

/// Requirements 1.1 to 1.5, 2.x, 3.x and 4.3 of bank-statement-formats, and
/// 6.1 of bank-rules: a file goes through the worker into the review queue,
/// with the rule's suggestion on the lines it wins and nothing posted.
#[tokio::test(flavor = "multi_thread")]
async fn mt940_and_camt053_files_import_end_to_end() {
    let Some(w) = world().await else { return };
    let books = &w.a;
    let worker = w.worker(books).await;
    let rule = w
        .save(books, w.rule(books, "account charges", "fees"))
        .await;

    w.import(books, &worker, books.euro_bank, ("MT940", "mt940"), MT940)
        .await;
    let queue = w.items(books, "banking/review_queue?limit=200").await;
    assert_eq!(queue.len(), 6, "{queue:#?}");
    let find = |queue: &[Value], text: &str| {
        queue
            .iter()
            .find(|i| i["description"].as_str().unwrap_or_default().contains(text))
            .unwrap_or_else(|| panic!("{text}: {queue:#?}"))
            .clone()
    };
    let retainer = find(&queue, "Invoice 2024-031 design retainer March");
    assert_eq!(retainer["amount"], "1815.0000");
    assert_eq!(retainer["direction"], "IN");
    assert_eq!(retainer["currency"], "EUR");
    assert_eq!(retainer["payee"], "Atelier Verbeek BV");
    assert_eq!(retainer["reference"], "INV-2024-031");
    assert_eq!(retainer["booking_date"], "2024-03-05");
    assert!(retainer["rule_suggestion"].is_null());
    let rent = find(&queue, "Office rent March 2024");
    assert_eq!(rent["payee"], "Harbour Properties BV");
    let charges = find(&queue, "Monthly account charges February");
    assert_eq!(charges["rule_suggestion"]["name"], rule["name"]);
    assert_eq!(charges["rule_suggestion"]["rule_id"], rule["rule_id"]);
    assert_eq!(charges["rule_suggestion"]["auto_apply"], false);
    // The reversal is money in, so the money-out rule leaves it alone.
    let reversal = find(&queue, "Reversal of account charges");
    assert_eq!(reversal["direction"], "IN");
    assert!(reversal["rule_suggestion"].is_null());

    // The same transactions in another file are recognised by their references.
    let mut again = MT940.to_vec();
    again.extend_from_slice(b"\n");
    w.import(books, &worker, books.euro_bank, ("MT940", "mt940"), &again)
        .await;
    assert_eq!(
        w.items(books, "banking/review_queue?limit=200").await.len(),
        6
    );

    w.import(
        books,
        &worker,
        books.euro_bank,
        ("CAMT053", "camt053"),
        CAMT053,
    )
    .await;
    let queue = w.items(books, "banking/review_queue?limit=200").await;
    assert_eq!(queue.len(), 12);
    assert_eq!(find(&queue, "Order 501")["amount"], "1250.4000");
    assert_eq!(find(&queue, "Order 501")["payee"], "Paper Mill Ltd");
    assert_eq!(
        find(&queue, "Invoice 2024-040")["payee"],
        "Lindgren & Söhne"
    );
    let quarterly = find(&queue, "Quarterly account charges");
    assert_eq!(quarterly["rule_suggestion"]["name"], rule["name"]);

    let imports = w
        .sql(
            books,
            "SELECT source_kind, status, assumptions::text AS notes FROM bank_imports \
             WHERE source_kind <> 'CSV' ORDER BY staged_at",
        )
        .await;
    assert_eq!(imports.len(), 3);
    for import in &imports {
        assert_eq!(import["status"], "COMMITTED");
        let notes = import["notes"].as_str().unwrap();
        assert!(notes.contains("balance_reconciled:statement1"), "{notes}");
        assert!(!notes.contains("balance_mismatch"), "{notes}");
    }
    // Suggested, never posted.
    assert_eq!(w.count(books, "book_journals").await, 0);

    // The parser and the kind have to agree, and a wrong file is refused by name.
    let stage = |kind: &str, parser: &str, content: &[u8]| {
        json!({
            "bank_account_id": books.euro_bank, "source_kind": kind, "source_name": "x",
            "content": content, "parser_name": parser, "parser_version": 1, "mapping": {},
        })
    };
    for (kind, parser) in [("MT940", "camt053"), ("CAMT053", "mt940"), ("CSV", "mt940")] {
        let reason = w
            .refused(books, "banking.import.stage", stage(kind, parser, MT940))
            .await;
        assert!(reason.contains("parser_kind_mismatch"), "{reason}");
    }
    let staged = w
        .run(
            books,
            "banking.import.stage",
            stage("MT940", "mt940", b"date,amount\n2024-03-05,42.50\n"),
        )
        .await;
    let reason = w
        .refused(
            books,
            "banking.import.parse",
            json!({"import_id": staged["import_id"]}),
        )
        .await;
    assert!(reason.contains("mt940_no_statement"), "{reason}");

    // An account can declare either format.
    for connector in ["MT940", "CAMT053"] {
        w.run(
            books,
            "banking.account.open",
            json!({
                "account_key": connector, "display_name": connector, "institution": null,
                "currency": "EUR", "external_ref_masked": "****1234", "connector": connector,
                "posting_role": "LEDGER", "ledger_account_id": books.accounts["euro_bank"],
                "clearing_account_id": null, "party_id": null,
            }),
        )
        .await;
    }
    w.finish().await;
}

/// A rupee MT940 statement dated today, money out only.
fn statement(reference: &str, lines: &[(i64, &str)]) -> Vec<u8> {
    let day = chrono::Utc::now().date_naive().format("%y%m%d").to_string();
    let amount = |cents: i64| format!("{},{:02}", cents / 100, cents % 100);
    let total: i64 = lines.iter().map(|(cents, _)| cents).sum();
    let mut file = format!(
        ":20:{reference}\n:25:X\n:28C:1\n:60F:C{day}INR{}\n",
        amount(total)
    );
    for (i, (cents, text)) in lines.iter().enumerate() {
        file.push_str(&format!(
            ":61:{day}D{}NTRFNONREF//{reference}{i}\n:86:{text}\n",
            amount(*cents)
        ));
    }
    file.push_str(&format!(":62F:C{day}INR0,\n"));
    file.into_bytes()
}

/// Requirements 6.2 to 6.6: off by default; when a person turns it on the
/// worker's import posts under that person's current authority, only for the
/// lines the rule wins, and stops when they lose the role.
#[tokio::test(flavor = "multi_thread")]
async fn auto_apply_posts_with_the_persons_authority_and_stops_without_it() {
    let Some(w) = world().await else { return };
    let books = &w.a;
    let worker = w.worker(books).await;
    let (manager, manager_token) = w.member(books, "FINANCE_MANAGER").await;

    let mut auto = w.rule(books, "account charges", "fees");
    auto["auto_apply"] = json!(true);
    let (status, body) = w
        .command_as(
            books,
            &manager_token,
            "banking.rule.upsert",
            "auto-on",
            auto.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let auto_rule = body["receipt"]["result"].clone();
    assert_eq!(auto_rule["auto_apply"], true);
    assert_eq!(id(&auto_rule["auto_apply_set_by_id"]), manager);
    let suggest = w.save(books, w.rule(books, "rent", "rent")).await;
    assert_eq!(suggest["auto_apply"], false);
    // First in the order, so it wins a line both match, and only suggests.
    let mut shield = w.rule(books, "disputed", "phone");
    shield["priority"] = json!(1);
    let shield = w.save(books, shield).await;
    w.run(
        books,
        "banking.rule.reorder",
        json!({"rule_ids": [shield["rule_id"], auto_rule["rule_id"], suggest["rule_id"]]}),
    )
    .await;

    let mt940 = ("MT940", "mt940");
    let lines = [
        (1250, "Account charges"),
        (90_000, "Office rent"),
        (300, "Disputed account charges"),
    ];
    let one = w
        .import(books, &worker, books.bank, mt940, &statement("ONE", &lines))
        .await;
    assert_eq!(w.posted_by_rules(books, one).await, 1);
    let posted = w
        .sql(
            books,
            "SELECT c.principal_kind, c.principal_id, c.idempotency_key, \
                    c.result->>'journal_id' AS journal, l.description \
             FROM command_receipts c JOIN bank_statement_lines l \
               ON l.bank_line_id::text = c.result->>'bank_line_id' \
             WHERE c.operation = 'banking.line.categorize'",
        )
        .await;
    assert_eq!(posted.len(), 1, "{posted:#?}");
    assert_eq!(posted[0]["description"], "Account charges");
    assert_eq!(posted[0]["principal_kind"], "USER");
    assert_eq!(id(&posted[0]["principal_id"]), manager);
    assert!(posted[0]["idempotency_key"]
        .as_str()
        .unwrap()
        .starts_with(&format!(
            "bank-rule:a:{}:",
            auto_rule["rule_id"].as_str().unwrap()
        )));
    assert_eq!(
        w.debits(books, &posted[0]["journal"]).await,
        vec![books.accounts["fees"]]
    );
    let queue = w.items(books, "banking/review_queue?limit=200").await;
    assert_eq!(queue.len(), 2, "{queue:#?}");
    for item in &queue {
        let expected = match item["description"].as_str().unwrap() {
            "Office rent" => &suggest,
            _ => &shield,
        };
        assert_eq!(item["rule_suggestion"]["rule_id"], expected["rule_id"]);
    }
    let listed = w.items(books, "banking/list_rules").await;
    let applied = |listed: &[Value], rule: &Value| {
        listed
            .iter()
            .find(|r| r["rule_id"] == rule["rule_id"])
            .unwrap()["applied_count"]
            .clone()
    };
    assert_eq!(applied(&listed, &auto_rule), 1);
    assert_eq!(applied(&listed, &suggest), 0);

    // The person is no longer allowed to post: the import stands, nothing posts.
    w.registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.entity_memberships SET role = 'DATA_ENTRY' \
             WHERE user_id = '{manager}'"
        ))
        .await
        .unwrap();
    w.import(
        books,
        &worker,
        books.bank,
        mt940,
        &statement("TWO", &[(1300, "Account charges")]),
    )
    .await;
    assert_eq!(w.count(books, "book_journals").await, 1);
    let queue = w.items(books, "banking/review_queue?limit=200").await;
    assert_eq!(queue.len(), 3);
    assert!(queue
        .iter()
        .any(|i| i["rule_suggestion"]["rule_id"] == auto_rule["rule_id"]));

    // Someone who may post saves the rule: from then on it posts as them.
    let mut taken_over = auto.clone();
    taken_over["rule_id"] = auto_rule["rule_id"].clone();
    taken_over["expected_version"] = listed
        .iter()
        .find(|r| r["rule_id"] == auto_rule["rule_id"])
        .unwrap()["row_version"]
        .clone();
    let taken_over = w.save(books, taken_over).await;
    assert_eq!(id(&taken_over["auto_apply_set_by_id"]), books.owner);
    w.import(
        books,
        &worker,
        books.bank,
        mt940,
        &statement("THREE", &[(1400, "Account charges")]),
    )
    .await;
    assert_eq!(w.count(books, "book_journals").await, 2);

    // Switched off, it posts and suggests nothing and keeps its place. The
    // person switching it on again is the one it posts as.
    let set_paused = |paused: bool, version: &Value| json!({"rule_id": auto_rule["rule_id"], "expected_version": version, "paused": paused});
    let off = w
        .run(
            books,
            "banking.rule.set_paused",
            set_paused(true, &taken_over["row_version"]),
        )
        .await;
    assert_eq!(off["paused"], true);
    assert_eq!(off["status"], "ACTIVE");
    assert_eq!(off["priority"], taken_over["priority"]);
    let four = w
        .import(
            books,
            &worker,
            books.bank,
            mt940,
            &statement("FOUR", &[(1500, "Account charges")]),
        )
        .await;
    assert_eq!(w.posted_by_rules(books, four).await, 0);
    assert_eq!(w.count(books, "book_journals").await, 2);
    let queue = w.items(books, "banking/review_queue?limit=200").await;
    assert!(queue
        .iter()
        .all(|i| i["rule_suggestion"]["rule_id"] != auto_rule["rule_id"]));
    let (deputy, deputy_token) = w.member(books, "FINANCE_MANAGER").await;
    let (status, body) = w
        .command_as(
            books,
            &deputy_token,
            "banking.rule.set_paused",
            "resume",
            set_paused(false, &off["row_version"]),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let on = body["receipt"]["result"].clone();
    assert_eq!(on["paused"], false);
    assert_eq!(id(&on["auto_apply_set_by_id"]), deputy);
    // Asking for what already is changes nothing, but needs the right version.
    let same = w
        .run(
            books,
            "banking.rule.set_paused",
            set_paused(false, &on["row_version"]),
        )
        .await;
    assert_eq!(same["row_version"], on["row_version"]);
    let (status, body) = w
        .try_run(
            books,
            "banking.rule.set_paused",
            set_paused(true, &off["row_version"]),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // Nobody but a person with the rights can switch it on.
    let draft = RuleDraft {
        name: "By a service".into(),
        direction: Direction::Out,
        text_op: TextOp::Equals,
        text_value: "x".into(),
        amount_min: None,
        amount_max: None,
        bank_account_id: None,
        account_id: books.accounts["fees"],
        tax_code: None,
        catalog_item_id: None,
        hsn_sac: None,
        party_id: None,
        memo: None,
        priority: None,
        auto_apply: true,
    };
    assert!(
        rules::upsert(&w.registry, &worker, "by-a-service", None, draft)
            .await
            .is_err()
    );
    auto["name"] = json!("Another");
    let (status, body) = w
        .command_as(
            books,
            &manager_token,
            "banking.rule.upsert",
            "auto-on-2",
            auto.clone(),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    // Nor for a rule that would issue a bill.
    let vendor = w
        .run(
            books,
            "commercial.party.create",
            json!({"display_name": "Supply Co", "party_kind": "ORGANIZATION",
                   "external_ref": null, "notes": "", "roles": ["VENDOR"], "addresses": [],
                   "channels": [], "tax_identities": []}),
        )
        .await;
    auto["party_id"] = vendor["party_id"].clone();
    let reason = w.refused(books, "banking.rule.upsert", auto).await;
    assert!(
        reason.contains("auto_apply_needs_a_journal_rule"),
        "{reason}"
    );
    w.finish().await;
}

// ---------------------------------------------------------------------------
// examples: managing and applying
// ---------------------------------------------------------------------------

/// Requirements 1.x and 3.x.
#[tokio::test(flavor = "multi_thread")]
async fn rules_are_managed_with_the_right_authority_and_versions() {
    let Some(w) = world().await else { return };
    let books = &w.a;
    let op = "banking.rule.upsert";
    let (_, clerk) = w.member(books, "DATA_ENTRY").await;

    // A clerk may match lines and read the rules, but not post, so not manage.
    let (status, body) = w
        .command_as(books, &clerk, op, "clerk", w.rule(books, "x", "fees"))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.to_string().contains("journal:post"), "{body}");

    let mut draft = w.rule(books, "fees", "fees");
    draft["name"] = json!("Bank fees");
    draft["amount_min"] = json!("1.5");
    draft["amount_max"] = json!("500");
    draft["bank_account_id"] = json!(books.bank);
    let one = w.save(books, draft.clone()).await;
    assert_eq!(one["created"], true);
    assert_eq!(one["priority"], 1);
    assert_eq!(one["amount_min"], "1.5000");
    assert_eq!(one["amount_max"], "500.0000");
    assert_eq!(one["bank_account_name"], "Test bank");
    assert_eq!(one["account_number"], "6991");
    assert_eq!(id(&one["created_by_id"]), books.owner);
    let two = w.save(books, w.rule(books, "rent", "rent")).await;
    assert_eq!(two["priority"], 2);
    let (status, body) = w.read_as(books, &clerk, "banking/list_rules").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["items"].as_array().unwrap().len(), 2);

    // What a rule points at has to be there and in use.
    let nowhere = json!(Uuid::new_v4());
    for (field, value, expected) in [
        ("name", json!("BANK FEES"), "rule_name_taken"),
        ("account_id", nowhere.clone(), "account_not_active"),
        ("party_id", nowhere.clone(), "contact_not_active"),
        (
            "bank_account_id",
            nowhere.clone(),
            "bank_account_not_active",
        ),
        (
            "account_id",
            json!(books.accounts["bank"]),
            "account_is_the_bank_account",
        ),
        ("tax_code", json!("GST18"), "vendor_required_for_tax"),
        ("text_op", json!("REGEX"), "text_op"),
        ("hsn_sac", json!("998314"), "purchase_facts_need_a_bill"),
        (
            "itc_override",
            json!({"outcome": "ELIGIBLE", "reason": "Because it is"}),
            "decided_for_each_line",
        ),
        ("amount_max", json!(500.0), "amount_max"),
    ] {
        let mut bad = draft.clone();
        if field != "name" {
            bad["name"] = json!("Another");
        }
        bad[field] = value;
        let reason = w.refused(books, op, bad).await;
        assert!(reason.contains(expected), "{field}: {reason}");
    }

    // A rule that makes a bill keeps what the money buys, as a code or an item.
    let vendor = w
        .run(
            books,
            "commercial.party.create",
            json!({"display_name": "Studio Nine", "party_kind": "ORGANIZATION",
                   "external_ref": null, "notes": "", "roles": ["VENDOR"], "addresses": [],
                   "channels": [], "tax_identities": []}),
        )
        .await;
    let mut coded = w.rule(books, "design", "fees");
    coded["party_id"] = vendor["party_id"].clone();
    coded["hsn_sac"] = json!("998391");
    let shown = w
        .read(
            books,
            &format!(
                "banking/preview_rules?candidate={}",
                urlencode(&coded.to_string())
            ),
        )
        .await;
    // No tax code, so a bill with no tax to claim.
    assert_eq!(shown["input_credit"]["makes"], "BILL", "{shown}");
    assert_eq!(shown["input_credit"]["why"], "NO_TAX");
    let coded = w.save(books, coded).await;
    assert_eq!(coded["hsn_sac"], "998391");
    assert_eq!(coded["catalog_item_id"], Value::Null);
    w.run(
        books,
        "banking.rule.archive",
        json!({"rule_id": coded["rule_id"], "expected_version": coded["row_version"]}),
    )
    .await;

    // Changing needs the version that was read.
    draft["rule_id"] = one["rule_id"].clone();
    draft["expected_version"] = json!(1);
    draft["memo"] = json!("Bank fee");
    let edited = w.save(books, draft.clone()).await;
    assert_eq!(edited["created"], false);
    assert_eq!(edited["row_version"], 2);
    assert_eq!(edited["priority"], 1);
    let (status, body) = w.try_run(books, op, draft).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // The order names every active rule, once.
    let order = |ids: Vec<&Value>| json!({ "rule_ids": ids });
    let (r1, r2) = (&one["rule_id"], &two["rule_id"]);
    for bad in [vec![r1], vec![r1, r1], vec![r1, r2, &nowhere], vec![]] {
        let reason = w.refused(books, "banking.rule.reorder", order(bad)).await;
        assert!(reason.contains("every_active_rule_once"), "{reason}");
    }
    w.run(books, "banking.rule.reorder", order(vec![r2, r1]))
        .await;
    let names: Vec<Value> = w
        .items(books, "banking/list_rules?status=ACTIVE")
        .await
        .iter()
        .map(|r| r["rule_id"].clone())
        .collect();
    assert_eq!(names, vec![r2.clone(), r1.clone()]);

    // Archiving is for good, and frees the name.
    let archive = json!({"rule_id": r1, "expected_version": 3});
    let archived = w.run(books, "banking.rule.archive", archive.clone()).await;
    assert_eq!(archived["status"], "ARCHIVED");
    assert_eq!(id(&archived["archived_by_id"]), books.owner);
    let reason = w.refused(books, "banking.rule.archive", archive).await;
    assert!(reason.contains("rule_archived"), "{reason}");
    let mut reused = w.rule(books, "fees", "fees");
    reused["name"] = json!("Bank fees");
    w.save(books, reused).await;
    assert_eq!(
        w.items(books, "banking/list_rules?status=ARCHIVED")
            .await
            .len(),
        2
    );
    w.finish().await;
}

/// Requirements 4.1 and 5.x: previewing an unsaved rule and an edit, and every
/// kind of outcome in one request.
#[tokio::test(flavor = "multi_thread")]
async fn previews_and_mixed_applies_say_what_happened_per_line() {
    let Some(w) = world().await else { return };
    let books = &w.a;
    let op = "banking.rule.apply";
    let mut draft = w.rule(books, "tea", "fees");
    draft["memo"] = json!("Tea for the office");
    let candidate = urlencode(&draft.to_string());
    let tea = w.line(books, 1000, "TEA  house").await;
    let by_hand = w.line(books, 2000, "tea shop").await;
    let recorded = w.line(books, 3000, "tea garden").await;
    let coffee = w.line(books, 4000, "coffee").await;

    // Not saved yet: it is previewed, and nothing is suggested.
    let shown = w
        .read(
            books,
            &format!("banking/preview_rules?candidate={candidate}"),
        )
        .await;
    assert_eq!(shown["scanned"], 4);
    let items = shown["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert!(items.iter().all(|i| i["winner"]["rule_id"].is_null()));
    // Nor does it need a name or an account yet: only what it matches.
    let bare = urlencode(
        &json!({"direction": "OUT", "text_op": "CONTAINS", "text_value": "tea",
                "account_id": null})
        .to_string(),
    );
    let shown = w
        .items(books, &format!("banking/preview_rules?candidate={bare}"))
        .await;
    assert_eq!(shown.len(), 3);
    assert!(shown.iter().all(|i| i["winner"]["account_id"].is_null()));
    // The walk pages over the lines, not the matches.
    let page = w
        .read(
            books,
            &format!("banking/preview_rules?candidate={candidate}&limit=3"),
        )
        .await;
    assert_eq!(page["scanned"], 3);
    assert!(page["next_cursor"].is_string());

    let rule = w.save(books, draft.clone()).await;
    // An edit is tried in the rule's place.
    draft["text_value"] = json!("coffee");
    let shown = w
        .items(
            books,
            &format!(
                "banking/preview_rules?rule_id={}&candidate={}",
                rule["rule_id"].as_str().unwrap(),
                urlencode(&draft.to_string())
            ),
        )
        .await;
    assert_eq!(shown.len(), 1);
    assert_eq!(id(&shown[0]["bank_line_id"]), coffee);
    let (status, body) = w
        .read_as(
            books,
            &books.token,
            "banking/preview_rules?candidate=%7B%7D",
        )
        .await;
    assert!(status.is_client_error(), "{body}");

    w.run(
        books,
        "banking.line.categorize",
        json!({"bank_line_id": by_hand, "book_id": books.book,
               "account_id": books.accounts["rent"], "memo": "By hand"}),
    )
    .await;
    // The money of the third line is already in the books.
    w.run(
        books,
        "purchases.expense.record",
        json!({"book_id": books.book, "bank_account_id": books.bank,
               "expense_date": chrono::Utc::now().date_naive().to_string(), "currency": "INR",
               "amount": money(3000), "account_id": books.accounts["fees"], "memo": "Tea"}),
    )
    .await;
    let missing = Uuid::new_v4();
    let rule_id = &rule["rule_id"];
    let journals = w.count(books, "book_journals").await;
    let mut payload = w.apply_payload(
        books,
        &[
            (tea, rule_id),
            (by_hand, rule_id),
            (recorded, rule_id),
            (coffee, rule_id),
            (missing, rule_id),
        ],
    );
    let result = w.run(books, op, payload.clone()).await;
    assert_eq!(
        (
            &result["categorised"],
            &result["already_categorised"],
            &result["refused"]
        ),
        (&json!(1), &json!(1), &json!(3)),
        "{result}"
    );
    let reasons: Vec<&str> = result["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["reason"].as_str().unwrap_or_default())
        .collect();
    assert!(
        reasons[2].starts_with("FORBIDDEN:already_recorded:"),
        "{reasons:?}"
    );
    assert_eq!(reasons[3], "no_rule_matches");
    assert_eq!(reasons[4], "line_not_found");
    assert_eq!(w.count(books, "book_journals").await, journals + 1);
    let entry = w
        .sql(
            books,
            &format!(
                "SELECT description FROM book_journals WHERE id = '{}'",
                result["lines"][0]["journal_id"].as_str().unwrap()
            ),
        )
        .await;
    assert!(entry[0]["description"]
        .as_str()
        .unwrap()
        .contains("Tea for the office"));

    // The rule the person saw has changed since.
    payload["lines"] = json!([{"bank_line_id": recorded, "rule_id": rule_id,
                               "expected_rule_version": 7}]);
    let result = w.run(books, op, payload.clone()).await;
    assert_eq!(result["lines"][0]["reason"], "rule_changed");

    // Too many, none, or the same line twice: refused whole.
    let line = |line: Uuid| json!({"bank_line_id": line, "rule_id": rule_id});
    let many: Vec<Value> = (0..101).map(|_| line(Uuid::new_v4())).collect();
    for (lines, expected) in [
        (many, "batch_too_large"),
        (vec![], "lines_required"),
        (vec![line(coffee), line(coffee)], "line_named_twice"),
    ] {
        payload["lines"] = json!(lines);
        let reason = w.refused(books, op, payload.clone()).await;
        assert!(reason.contains(expected), "{reason}");
    }

    // Applying needs what categorising needs: a clerk's lines are refused, one
    // by one, and stay in the queue.
    let (_, clerk) = w.member(books, "DATA_ENTRY").await;
    let more = w.line(books, 5000, "tea").await;
    payload["lines"] = json!([line(more)]);
    let (status, body) = w.command_as(books, &clerk, op, "clerk", payload).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let outcome = &body["receipt"]["result"]["lines"][0];
    assert_eq!(outcome["outcome"], "REFUSED", "{body}");
    assert!(outcome["reason"].as_str().unwrap().contains("journal:post"));
    assert_eq!(w.status(books, more).await, "QUEUED");
    w.finish().await;
}

/// The sorted lists (`api::v2::suite::sorting`): every allowed column, both
/// ways, over ties and blanks; anything else is refused.
#[tokio::test(flavor = "multi_thread")]
async fn sorted_lists_page_without_gaps() {
    let Some(w) = world().await else { return };
    let books = &w.a;
    for (cents, text) in [
        (500, "Rent 10"),
        (500, "rent 9"),
        (700, "Phone"),
        (500, ""),
        (90_000, "Rent 9"),
        (700, ""),
        (100, "Zed"),
        (500, "Rent 10"),
        (800, "ACME"),
    ] {
        w.line(books, cents, text).await;
    }
    let queue = "banking/review_queue";
    w.sorts_hold(
        books,
        queue,
        "bank_line_id",
        &["line", "date", "account", "amount"],
        9,
    )
    .await;
    let world = &w;
    let read = |order: &'static str, key: &'static str| async move {
        world
            .items(books, &format!("{queue}?{order}"))
            .await
            .iter()
            .map(|i| i[key].as_str().unwrap_or_default().to_string())
            .collect::<Vec<_>>()
    };
    // Digits by value, case ignored, nothing to order by last either way.
    let up = read("sort=line", "description").await;
    assert_eq!(up[0], "ACME");
    assert_eq!(up[1], "Phone");
    assert!(up[2..4].iter().all(|t| t.eq_ignore_ascii_case("rent 9")));
    assert_eq!(up[4..7], ["Rent 10", "Rent 10", "Zed"]);
    assert_eq!(up[7..], ["", ""]);
    let down = read("sort=line&direction=desc", "description").await;
    assert_eq!(down[0], "Zed");
    assert_eq!(down[7..], ["", ""]);
    let amounts = read("sort=amount&direction=desc", "amount").await;
    assert_eq!(amounts[..2], [money(90_000), money(800)]);

    // A narration as long as a bank may send still pages.
    for n in 0..6 {
        let text = format!("{} \u{20b9} {n}", "NEFT 1 2 3 4 ".repeat(150));
        w.line(books, 60 + n, &text).await;
    }
    w.sorts_hold(books, queue, "bank_line_id", &["line"], 15)
        .await;

    let mut parties = Vec::new();
    for name in ["Shop 10", "shop 9", "Atlas"] {
        let party = w
            .run(
                books,
                "commercial.party.create",
                json!({"display_name": name, "party_kind": "ORGANIZATION", "external_ref": null,
                       "notes": "", "roles": ["CUSTOMER"], "addresses": [], "channels": [],
                       "tax_identities": []}),
            )
            .await;
        parties.push(party["party_id"].clone());
    }
    for n in 0..7usize {
        w.run(
            books,
            "commercial.document.draft",
            json!({"kind": "INVOICE", "party_id": parties[n % 3], "book_id": books.book,
                   "series_id": null, "currency": if n % 2 == 0 { "INR" } else { "EUR" },
                   "payment_terms_id": null,
                   "due_date": if n % 3 == 0 { json!(null) } else { json!("2026-12-31") },
                   "original_header_id": null, "independent_credit_reason": null,
                   "doc_discount_percent": null, "doc_discount_amount": null, "memo": "Work",
                   "source_channel": "WEB",
                   "lines": [{"catalog_item_id": null, "description": "Work", "quantity": "1",
                              "unit_price": money(100 * (n as i64 % 4 + 1)), "uom_code": null,
                              "discount_percent": null, "tax_code": null, "tax_mode": null,
                              "account_id": books.accounts["income"], "dimension_set_id": null,
                              "source_line_ref": null}]}),
        )
        .await;
    }
    let documents = "commercial/list_with_status";
    w.sorts_hold(
        books,
        documents,
        "header_id",
        &[
            "contact", "number", "issued", "due", "created", "status", "total", "amount",
        ],
        7,
    )
    .await;
    let names: Vec<Value> = w
        .items(books, &format!("{documents}?sort=contact"))
        .await
        .iter()
        .map(|i| i["party_name"].clone())
        .collect();
    assert_eq!(names[0], "Atlas");
    assert_eq!(names[2], "shop 9");
    assert_eq!(names[6], "Shop 10");
    w.sorts_hold(
        books,
        "expenses/list_claims",
        "claim_id",
        &[
            "claimant",
            "reference",
            "date",
            "status",
            "amount",
            "created",
        ],
        0,
    )
    .await;

    // Only the listed columns, and a cursor only for the order it was made for.
    let first = w
        .read(books, &format!("{queue}?sort=date&direction=desc&limit=2"))
        .await;
    let cursor = first["next_cursor"].as_str().unwrap();
    for bad in [
        "sort=raw".to_string(),
        "sort=date&direction=down".to_string(),
        "direction=desc".to_string(),
        format!("sort=date&cursor={cursor}"),
        format!("sort=amount&direction=desc&cursor={cursor}"),
    ] {
        let (status, body) = w
            .read_as(books, &books.token, &format!("{queue}?{bad}"))
            .await;
        assert!(status.is_client_error(), "{bad}: {status} {body}");
    }
    w.finish().await;
}
