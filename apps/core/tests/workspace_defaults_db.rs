//! Database-backed proofs for workspace defaults (spec
//! `.kiro/specs/standard-layout/`, requirement 5): a provisioned workspace
//! trades with no setup, the start-up sweep adds only what is missing, once,
//! and a workspace's own choices are left alone.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test workspace_defaults_db
//! ```
//!
//! With the host unset every database test prints a notice and passes.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_lib::config::{DbTarget, Settings};
use core_lib::db::DbRegistry;
use core_lib::finance::identity::{self, defaults, OrganizationTarget, ProvisionCompanyRequest};
use core_lib::workspaces::{schema_name, Preferences, OWNER_SCOPES};
use http_body_util::BodyExt;
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "workspace-defaults-test-secret";

struct World {
    admin: DatabaseConnection,
    name: String,
    registry: Arc<DbRegistry>,
    router: axum::Router,
    tenant: Uuid,
    entity: Uuid,
    book: Uuid,
    token: String,
    owner: Uuid,
}

async fn world() -> Option<World> {
    let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
        eprintln!("workspace_defaults_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
    let name = format!("lm_wd_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
        "first-company",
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
    let schema = schema_name(tenant);
    let claims = json!({
        "sub": owner.to_string(),
        "iat": chrono::Utc::now().timestamp(),
        "exp": chrono::Utc::now().timestamp() + 3600,
        "active_tenant_context": tenant.to_string(),
        "tenant_mappings": [{
            "tenant_id": tenant.to_string(),
            "schema_name": schema,
            "scopes": OWNER_SCOPES,
        }],
    });
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .expect("token");
    let router = core_lib::app_router_with(Some(registry.clone()));
    let mut world = World {
        admin,
        name,
        registry,
        router,
        tenant,
        entity,
        book: Uuid::nil(),
        token,
        owner,
    };
    let book = world
        .sql("SELECT primary_book_id FROM legal_entity_profile")
        .await[0]["primary_book_id"]
        .clone();
    world.book = id(&book);
    Some(world)
}

fn id(value: &Value) -> Uuid {
    Uuid::parse_str(value.as_str().unwrap_or_else(|| panic!("id, got {value}"))).expect("uuid")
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

    async fn exec(&self, query: &str) {
        let tx = self.scoped().await;
        tx.execute_unprepared(query)
            .await
            .unwrap_or_else(|e| panic!("{query}: {e}"));
        tx.commit().await.unwrap();
    }

    /// Everything the defaults may write, plus the receipts that record it.
    async fn configuration(&self) -> Value {
        json!({
            "accounts": self.sql(
                "SELECT account_number, account_name, account_type, is_active \
                 FROM chart_of_accounts ORDER BY account_number").await,
            "roles": self.sql(
                "SELECT m.account_role, m.currency, a.account_number, m.row_version \
                 FROM account_role_mappings m JOIN chart_of_accounts a ON a.id = m.account_id \
                 ORDER BY m.account_role, m.currency").await,
            "series": self.sql(
                "SELECT document_kind, code, prefix, numbering_scope, requires_approval, \
                 is_active, row_version FROM commercial_document_series \
                 ORDER BY document_kind, code").await,
            "receipts": self.sql(
                "SELECT operation, principal_kind, state FROM command_receipts \
                 WHERE operation = 'workspace.defaults.apply'").await,
        })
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

    fn headers(&self, builder: axum::http::request::Builder) -> axum::http::request::Builder {
        builder
            .header("authorization", format!("Bearer {}", self.token))
            .header("x-entity-id", self.entity.to_string())
            .header("x-book-id", self.book.to_string())
    }

    async fn read(&self, path: &str) -> Value {
        let request = self
            .headers(Request::builder().uri(format!("/api/v2/finance/reads/{path}")))
            .body(Body::empty())
            .unwrap();
        let (status, body) = self.request(request).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    async fn submit(&self, operation: &str, payload: Value) -> (StatusCode, Value) {
        let request = self
            .headers(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v2/finance/commands/{operation}")),
            )
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"idempotency_key": Uuid::new_v4().to_string(), "payload": payload})
                    .to_string(),
            ))
            .unwrap();
        self.request(request).await
    }

    async fn command(&self, operation: &str, payload: Value) -> Value {
        let (status, body) = self.submit(operation, payload).await;
        assert!(status.is_success(), "{operation}: {status} {body}");
        assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{operation}: {body}");
        body["receipt"]["result"].clone()
    }

    async fn party(&self, name: &str, role: &str) -> Uuid {
        let result = self
            .command(
                "commercial.party.create",
                json!({"display_name": name, "party_kind": "ORGANIZATION", "external_ref": null,
                       "notes": "", "roles": [role], "addresses": [], "channels": [],
                       "tax_identities": []}),
            )
            .await;
        id(&result["party_id"])
    }

    async fn draft(&self, kind: &str, party: Uuid, amount: &str, original: Option<Uuid>) -> Value {
        let today = today();
        self.command(
            "commercial.document.draft",
            json!({"kind": kind, "party_id": party, "book_id": self.book, "series_id": null,
                   "currency": "INR", "payment_terms_id": null, "due_date": today,
                   "original_header_id": original, "independent_credit_reason": null,
                   "doc_discount_percent": null, "doc_discount_amount": null, "memo": kind,
                   "source_channel": "WEB",
                   "lines": [{"catalog_item_id": null, "description": "Design", "quantity": "1",
                              "unit_price": amount, "uom_code": null, "discount_percent": null,
                              "tax_code": null, "tax_mode": null, "account_id": null,
                              "dimension_set_id": null, "source_line_ref": null}]}),
        )
        .await
    }

    async fn issue(&self, draft: &Value) -> (Uuid, String) {
        let header = id(&draft["header_id"]);
        let today = today();
        let version = draft["row_version"].as_i64().unwrap_or(1);
        self.command(
            "commercial.document.issue",
            json!({"header_id": header, "expected_version": version, "series_id": null,
                   "book_id": self.book, "accounting_date": today, "issue_date": today,
                   "approval_id": null, "rate_version_id": null}),
        )
        .await;
        let number = self
            .sql(&format!(
                "SELECT document_number FROM commercial_headers_v2 WHERE header_id = '{header}'"
            ))
            .await[0]["document_number"]
            .as_str()
            .expect("number")
            .to_string();
        (header, number)
    }

    async fn open_item(&self, side: &str, header: Uuid) -> Uuid {
        let data = self
            .read(&format!(
                "{side}/get_open_item_by_header?origin_header_id={header}"
            ))
            .await;
        id(&data["item"]["open_item_id"])
    }

    async fn account(&self, number: &str) -> Uuid {
        id(&self
            .sql(&format!(
                "SELECT id FROM chart_of_accounts WHERE account_number = '{number}'"
            ))
            .await[0]["id"])
    }

    async fn settle(
        &self,
        operation: &str,
        party: Uuid,
        amount: &str,
        target: Option<(Uuid, &str)>,
    ) {
        let targets: Vec<Value> = target
            .into_iter()
            .map(|(item, applied)| json!({"open_item_id": item, "amount": applied}))
            .collect();
        self.command(
            operation,
            json!({"source_ref": Uuid::new_v4().to_string(), "amount": amount, "currency": "INR",
                   "party_id": party, "book_id": self.book,
                   "funding_account_id": self.account("1200").await,
                   "accounting_date": today(), "channel": "MANUAL", "evidence_id": null,
                   "provider_source": null, "beneficiary_id": null, "targets": targets}),
        )
        .await;
    }
}

fn today() -> String {
    chrono::Utc::now().date_naive().to_string()
}

#[tokio::test]
async fn a_new_workspace_trades_with_no_setup() {
    let Some(world) = world().await else { return };
    let configured = world.configuration().await;
    assert_eq!(configured["roles"].as_array().unwrap().len(), 8);
    let series = configured["series"].as_array().unwrap();
    assert_eq!(series.len(), 5);
    assert!(series.iter().all(|s| s["requires_approval"] == false
        && s["numbering_scope"] == "CONTINUOUS"
        && s["is_active"] == true));
    assert_eq!(
        configured["receipts"],
        json!([{"operation": "workspace.defaults.apply",
                "principal_kind": "SERVICE_PRINCIPAL", "state": "SUCCEEDED"}])
    );

    let customer = world.party("Lumen Tea", "CUSTOMER").await;
    let vendor = world.party("Marigold Print", "VENDOR").await;

    let (quote, number) = world
        .issue(&world.draft("QUOTE", customer, "5000", None).await)
        .await;
    assert_eq!(number, "QUO-1", "{quote}");
    let (invoice, number) = world
        .issue(&world.draft("INVOICE", customer, "1000", None).await)
        .await;
    assert_eq!(number, "INV-1");
    let (_, number) = world
        .issue(
            &world
                .draft("CREDIT_NOTE", customer, "100", Some(invoice))
                .await,
        )
        .await;
    assert_eq!(number, "CRN-1");

    // Bill: register, approve, post.
    let draft = world.draft("BILL", vendor, "700", None).await;
    let header = id(&draft["header_id"]);
    let registered = world
        .command(
            "payables.bill.register",
            json!({"header_id": header, "vendor_reference": "MP-1", "vendor_invoice_date": today(),
                   "evidence_id": null, "beneficiary_id": null, "allow_ref_collision": false}),
        )
        .await;
    let bill = id(&registered["bill"]["bill_id"]);
    world
        .command(
            "payables.bill.submit",
            json!({"bill_id": bill, "accounting_date": today()}),
        )
        .await;
    world
        .command(
            "payables.bill.decide",
            json!({"bill_id": bill, "decision": "APPROVE", "reason": "ok"}),
        )
        .await;
    let version = world
        .read(&format!("commercial/get_header?header_id={header}"))
        .await["row_version"]
        .as_i64()
        .expect("row_version");
    world
        .command(
            "payables.bill.post",
            json!({"bill_id": bill, "header_id": header, "book_id": world.book,
                   "accounting_date": today(), "expected_version": version}),
        )
        .await;
    let (_, number) = world
        .issue(&world.draft("DEBIT_NOTE", vendor, "50", Some(header)).await)
        .await;
    assert_eq!(number, "DBN-1");

    // Money in and out, against the documents and ahead of them.
    let receivable = world.open_item("receivables", invoice).await;
    world
        .settle(
            "payments.receipt.record",
            customer,
            "900",
            Some((receivable, "900")),
        )
        .await;
    world
        .settle("payments.receipt.record", customer, "250", None)
        .await;
    let payable = world.open_item("payables", header).await;
    world
        .settle(
            "payments.payment.record",
            vendor,
            "650",
            Some((payable, "650")),
        )
        .await;
    world
        .settle("payments.payment.record", vendor, "120", None)
        .await;

    // Paid expenses and a bank line. Opening the bank account is the person's
    // own act; its ledger account is already in the chart.
    let bank = world
        .command(
            "banking.account.open",
            json!({"account_key": "current", "display_name": "Current account",
                   "institution": "Sample Bank", "currency": "INR",
                   "external_ref_masked": "****0000", "connector": "CSV",
                   "posting_role": "LEDGER", "ledger_account_id": world.account("1200").await}),
        )
        .await;
    let bank = id(&bank["bank_account_id"]);
    let expense = world.account("6000").await;
    for (vendor_party, amount) in [(None, "235"), (Some(vendor), "699")] {
        world
            .command(
                "purchases.expense.record",
                json!({"book_id": world.book, "bank_account_id": bank, "expense_date": today(),
                       "currency": "INR", "amount": amount, "account_id": expense,
                       "vendor_party_id": vendor_party, "memo": "Courier", "reference": null}),
            )
            .await;
    }
    let csv = format!("Date,Description,Amount\n{},BANK CHARGES,-59.00\n", today());
    let staged = world
        .command(
            "banking.import.stage",
            json!({"bank_account_id": bank, "source_kind": "CSV", "source_name": "s.csv",
                   "parser_name": "csv", "parser_version": 1,
                   "mapping": {"encoding": "utf-8", "delimiter": ",", "has_header": true,
                       "date_format": "%Y-%m-%d", "decimal_separator": ".",
                       "amount_mode": "SIGNED",
                       "columns": {"booking_date": "Date", "amount": "Amount",
                                   "description": "Description"},
                       "currency_default": "INR", "sign_rule": {"negative_is_debit": true}},
                   "content": csv.into_bytes()}),
        )
        .await;
    for operation in ["banking.import.parse", "banking.import.commit"] {
        world
            .command(operation, json!({"import_id": staged["import_id"]}))
            .await;
    }
    let line = id(&world
        .sql("SELECT bank_line_id FROM bank_statement_lines")
        .await[0]["bank_line_id"]);
    world
        .command(
            "banking.line.categorize",
            json!({"bank_line_id": line, "book_id": world.book, "account_id": expense,
                   "memo": "Bank charges"}),
        )
        .await;
    world.finish().await;
}

/// Put the workspace back where one created before the defaults stands.
const STRIP: &str = "DELETE FROM account_role_mappings; \
     DELETE FROM commercial_document_series; \
     DELETE FROM chart_of_accounts WHERE account_number IN ('1450', '2200'); \
     DELETE FROM command_receipts WHERE operation = 'workspace.defaults.apply';";

#[tokio::test]
async fn the_sweep_adds_what_is_missing_once() {
    let Some(world) = world().await else { return };
    let provisioned = world.configuration().await;

    world.exec(STRIP).await;
    // Two processes starting together.
    let (first, second) = tokio::join!(
        defaults::apply(&world.registry, world.tenant),
        defaults::apply(&world.registry, world.tenant)
    );
    first.expect("first");
    second.expect("second");
    let restored = world.configuration().await;
    for part in ["accounts", "roles", "series"] {
        assert_eq!(restored[part], provisioned[part], "{part}");
    }

    // The start-up path brings an older workspace up to date by itself.
    world.exec(STRIP).await;
    core_lib::db::bootstrap(&world.registry)
        .await
        .expect("bootstrap");
    assert_eq!(world.configuration().await, restored);

    // Again: nothing is written.
    core_lib::db::bootstrap(&world.registry)
        .await
        .expect("bootstrap");
    assert!(!defaults::apply(&world.registry, world.tenant)
        .await
        .expect("apply"));
    assert_eq!(world.configuration().await, restored);
    world.finish().await;
}

#[tokio::test]
async fn a_customised_workspace_keeps_its_own_choices() {
    let Some(world) = world().await else { return };
    world.exec(STRIP).await;
    let (command, user) = (Uuid::new_v4(), Uuid::new_v4());
    let (entity, book) = (world.entity, world.book);
    // Their own: a renamed receivables account, 1450 used for something else,
    // an approval-bound invoice series, a retired quote series, a quote prefix
    // that matches the default bill prefix, and one INR-only mapping.
    world
        .exec(&format!(
            "UPDATE chart_of_accounts SET account_name = 'Trade debtors' \
             WHERE account_number = '1100'; \
             INSERT INTO chart_of_accounts (id, account_number, account_name, account_type, \
             is_active) VALUES ('{command}', '1450', 'Prepaid rent', 'ASSET', TRUE); \
             INSERT INTO account_role_mappings (account_role_mapping_id, entity_id, book_id, \
             account_role, account_id, currency) \
             SELECT '{user}', '{entity}', '{book}', 'REVENUE_DEFAULT', id, 'INR' \
             FROM chart_of_accounts WHERE account_number = '4000'; \
             INSERT INTO commercial_document_series (series_id, entity_id, document_kind, code, \
             label, prefix, fiscal_profile, numbering_scope, next_number_start, \
             requires_approval, is_active) VALUES \
             ('{}', '{entity}', 'INVOICE', 'ACME', 'Ours', 'ACME/', 'STRICT', 'CONTINUOUS', 500, \
              TRUE, TRUE), \
             ('{}', '{entity}', 'QUOTE', 'OLD', 'Old', 'BIL-', 'RELAXED', 'CONTINUOUS', 1, \
              FALSE, FALSE)",
            Uuid::new_v4(),
            Uuid::new_v4(),
        ))
        .await;
    let before = world.configuration().await;
    assert!(defaults::apply(&world.registry, world.tenant)
        .await
        .expect("apply"));
    let after = world.configuration().await;

    // Everything they had is still there, byte for byte.
    for part in ["accounts", "roles", "series"] {
        for row in before[part].as_array().unwrap() {
            assert!(
                after[part].as_array().unwrap().contains(row),
                "{part} {row}"
            );
        }
    }
    let role = |name: &str| -> Vec<String> {
        after["roles"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["account_role"] == name)
            .map(|r| r["account_number"].as_str().unwrap().to_string())
            .collect()
    };
    assert!(
        role("AR_CONTROL").is_empty(),
        "their 1100 is not repurposed"
    );
    assert_eq!(
        role("REVENUE_DEFAULT"),
        ["4000"],
        "no second revenue mapping"
    );
    assert_eq!(role("VENDOR_ADVANCE"), ["1451"]);
    assert_eq!(role("AP_CONTROL"), ["2000"]);
    let prefixes = |kind: &str| -> Vec<String> {
        after["series"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["document_kind"] == kind)
            .map(|s| s["prefix"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(prefixes("INVOICE"), ["ACME/"]);
    assert_eq!(
        prefixes("QUOTE"),
        ["BIL-"],
        "their retired series stays retired"
    );
    assert_eq!(prefixes("BILL"), ["BIL/"]);

    assert!(!defaults::apply(&world.registry, world.tenant)
        .await
        .expect("again"));
    defaults::sweep(&world.registry).await;
    assert_eq!(world.configuration().await, after);
    world.finish().await;
}

/// A workspace created after the platform's worker exists is served by it at
/// once; one created before is picked up by the operator's backfill, once; and
/// a membership an operator ended, or a revoked worker, is never brought back.
#[tokio::test]
async fn a_new_workspace_is_served_by_the_platform_worker() {
    let Some(world) = world().await else { return };
    let scopes = vec!["ledger:read".to_string(), "ledger:write".to_string()];
    let worker = identity::register_service_principal(
        &world.registry,
        world.owner,
        world.entity,
        "fleet-worker",
        &scopes,
        "vault://fleet-worker",
        None,
    )
    .await
    .expect("worker principal");
    // Every test in this binary provisions; a principal that is not in their
    // database enrols nowhere, so setting this cannot touch them.
    std::env::set_var("FINANCE_WORKER_PRINCIPAL_ID", worker.id.to_string());

    let request = |name: &str| ProvisionCompanyRequest {
        organization: OrganizationTarget::New {
            name: format!("{name} Group"),
        },
        entity_display_name: name.to_string(),
        preferences: Preferences {
            base_currency: "INR".into(),
            country: "IN".into(),
            fiscal_year_start_month: 4,
            business_type: "service".into(),
        },
        accounting_timezone: "UTC".into(),
        country_pack_version: None,
    };
    let second = identity::provision_company(
        &world.registry,
        world.owner,
        "https://issuer.test",
        "second-company",
        &request("Birch Books"),
    )
    .await
    .expect("provision second")
    .result_entity_id
    .expect("entity");
    let served = || async {
        let mut ids: Vec<Uuid> = identity::entities_for_principal(&world.registry, worker.id)
            .await
            .expect("served entities")
            .iter()
            .map(|e| e.entity_id)
            .collect();
        ids.sort();
        ids
    };
    let mut both = vec![world.entity, second];
    both.sort();
    assert_eq!(served().await, both, "the new workspace is served at once");

    // Scopes are the worker's own, like its first membership.
    let granted = world
        .registry
        .catalog
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            format!(
                "SELECT array_to_string(granted_scopes, ',') AS scopes, role::text AS role \
                 FROM global_catalog.entity_memberships \
                 WHERE entity_id = '{second}' AND service_principal_id = '{}'",
                worker.id
            ),
        ))
        .await
        .unwrap()
        .expect("membership");
    assert_eq!(
        granted.try_get::<String>("", "scopes").unwrap(),
        "ledger:read,ledger:write"
    );
    assert_eq!(granted.try_get::<String>("", "role").unwrap(), "DATA_ENTRY");

    // A workspace from before enrolment existed: no row at all.
    let forget = format!(
        "DELETE FROM global_catalog.entity_memberships \
         WHERE entity_id = '{second}' AND service_principal_id = '{}'",
        worker.id
    );
    world
        .registry
        .catalog
        .execute_unprepared(&forget)
        .await
        .unwrap();
    assert_eq!(served().await, vec![world.entity]);
    let added = identity::enrol_service_principal_everywhere(&world.registry, worker.id, None)
        .await
        .expect("backfill");
    assert_eq!(added, 1);
    assert_eq!(served().await, both);
    let again = identity::enrol_service_principal_everywhere(&world.registry, worker.id, None)
        .await
        .expect("backfill again");
    assert_eq!(again, 0, "the backfill writes nothing the second time");

    // The allowlist narrows the backfill to the tenants it names.
    world
        .registry
        .catalog
        .execute_unprepared(&forget)
        .await
        .unwrap();
    let only_first = [world.tenant];
    let narrowed =
        identity::enrol_service_principal_everywhere(&world.registry, worker.id, Some(&only_first))
            .await
            .expect("narrowed backfill");
    assert_eq!(narrowed, 0);
    assert_eq!(served().await, vec![world.entity]);
    identity::enrol_service_principal_everywhere(&world.registry, worker.id, None)
        .await
        .expect("backfill");

    // An operator took the worker off this workspace: it stays off.
    world
        .registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.entity_memberships SET status = 'ENDED' \
             WHERE entity_id = '{second}' AND service_principal_id = '{}'",
            worker.id
        ))
        .await
        .unwrap();
    let revived = identity::enrol_service_principal_everywhere(&world.registry, worker.id, None)
        .await
        .expect("backfill");
    assert_eq!(revived, 0);
    assert_eq!(served().await, vec![world.entity]);

    // A revoked worker is enrolled nowhere.
    world
        .registry
        .catalog
        .execute_unprepared(&forget)
        .await
        .unwrap();
    identity::revoke_service_principal(&world.registry, world.owner, worker.id, worker.version)
        .await
        .expect("revoke");
    let after_revoke =
        identity::enrol_service_principal_everywhere(&world.registry, worker.id, None)
            .await
            .expect("backfill");
    assert_eq!(after_revoke, 0);
    world.finish().await;
}

/// The workspace list says what a person is in each workspace and leaves out
/// one they could not open.
#[tokio::test]
async fn the_workspace_list_gives_role_and_status_and_hides_suspended() {
    let Some(world) = world().await else { return };
    let listed = core_lib::auth::workspace_memberships(&world.registry, world.owner)
        .await
        .expect("list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].tenant_id, world.tenant.to_string());
    assert_eq!(listed[0].role, "COMPANY_OWNER");
    assert_eq!(listed[0].status, "ACTIVE");
    assert!(listed[0]
        .granted_scopes
        .contains(&"ledger:write".to_string()));

    world
        .registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.legal_entity_directory SET status = 'SUSPENDED' \
             WHERE tenant_id = '{}'",
            world.tenant
        ))
        .await
        .unwrap();
    let listed = core_lib::auth::workspace_memberships(&world.registry, world.owner)
        .await
        .expect("list");
    assert!(listed.is_empty(), "a suspended workspace is not offered");
    world.finish().await;
}

/// Put the workspace on `zone` and give the day it is there.
async fn day_in(world: &World, zone: &str) -> String {
    world
        .exec(&format!(
            "UPDATE legal_entity_profile SET accounting_timezone = '{zone}'"
        ))
        .await;
    world
        .sql(&format!(
            "SELECT (NOW() AT TIME ZONE '{zone}')::date::text AS d"
        ))
        .await[0]["d"]
        .as_str()
        .expect("a day")
        .to_string()
}

/// From 00:00 to 05:30 in India UTC still says yesterday; the workspace's clock
/// must not, whatever the hour the test runs at.
#[tokio::test]
async fn the_business_day_starts_at_midnight_in_india() {
    use core_lib::finance::clock;
    let Some(world) = world().await else { return };
    let day_at = |at: String| {
        let world = &world;
        async move {
            let at = chrono::DateTime::parse_from_rfc3339(&at)
                .expect("a moment")
                .with_timezone(&chrono::Utc);
            let tx = world.scoped().await;
            let read = clock::clock_at(&tx, &world.entity, at)
                .await
                .expect("the clock reads");
            tx.commit().await.unwrap();
            read.today.to_string()
        }
    };

    // Browsers report the old name, which this Postgres may not know.
    for zone in ["Asia/Kolkata", "Asia/Calcutta"] {
        world
            .exec(&format!(
                "UPDATE legal_entity_profile SET accounting_timezone = '{zone}'"
            ))
            .await;
        world.read("commercial/list_catalog_items").await;
        world.read("payments/run_candidates").await;
        // One second before midnight, then every quarter of an hour to 05:30.
        assert_eq!(
            day_at("2026-12-26T23:59:59+05:30".into()).await,
            "2026-12-26"
        );
        for minute in (0..=330).step_by(15) {
            let at = format!("2026-12-27T{:02}:{:02}:00+05:30", minute / 60, minute % 60);
            assert_eq!(day_at(at.clone()).await, "2026-12-27", "{zone} at {at}");
        }
        // The first minutes of a financial year belong to it.
        assert_eq!(
            day_at("2027-04-01T00:05:00+05:30".into()).await,
            "2027-04-01"
        );
    }

    day_in(&world, "UTC").await;
    assert_eq!(
        day_at("2026-12-27T00:00:00+05:30".into()).await,
        "2026-12-26"
    );
    // A zone Postgres does not know, and an entity that is not there, read as UTC.
    world
        .exec("UPDATE legal_entity_profile SET accounting_timezone = 'Not/AZone'")
        .await;
    assert_eq!(
        day_at("2026-12-27T05:00:00+05:30".into()).await,
        "2026-12-26"
    );
    let tx = world.scoped().await;
    let nobody = clock::clock(&tx, &Uuid::new_v4()).await.expect("reads");
    assert_eq!(nobody.timezone, "UTC");
    tx.commit().await.unwrap();
    world.finish().await;
}

/// Chrome says `Asia/Calcutta` in India. The company opens whether or not the
/// database knows that name, and is stored under the current one.
#[tokio::test]
async fn a_company_opens_with_indias_old_zone_name() {
    let Some(world) = world().await else { return };
    let made = identity::provision_company(
        &world.registry,
        world.owner,
        "https://issuer.test",
        "calcutta-company",
        &ProvisionCompanyRequest {
            organization: OrganizationTarget::New {
                name: "Cedar Group".into(),
            },
            entity_display_name: "Cedar Traders".into(),
            preferences: Preferences {
                base_currency: "INR".into(),
                country: "IN".into(),
                fiscal_year_start_month: 4,
                business_type: "service".into(),
            },
            accounting_timezone: "Asia/Calcutta".into(),
            country_pack_version: None,
        },
    )
    .await
    .expect("the company opens");
    let schema = schema_name(made.result_tenant_id.expect("tenant"));
    let stored = world
        .sql(&format!(
            "SELECT accounting_timezone AS zone FROM \"{schema}\".legal_entity_profile"
        ))
        .await;
    assert_eq!(stored, vec![json!({"zone": "Asia/Kolkata"})]);
    world.finish().await;
}

/// The reads and the assistant take today from the workspace, not from UTC: the
/// workspace is put in a zone where it is another day at this very moment.
#[tokio::test]
async fn today_is_the_workspaces_in_reads_prices_drafts_and_the_assistant() {
    use chrono::Timelike;
    let Some(world) = world().await else { return };
    let customer = world.party("Lumen Tea", "CUSTOMER").await;
    let draft = world.draft("INVOICE", customer, "1000", None).await;
    let header = id(&draft["header_id"]);
    // 12 hours behind until 11:00 UTC, 14 ahead after it.
    let zone = if chrono::Utc::now().hour() < 11 {
        "Etc/GMT+12"
    } else {
        "Pacific/Kiritimati"
    };
    let early = day_in(&world, zone).await;
    let utc = today();
    // A price that starts on the later of the two days is in force only where
    // that day has come.
    world
        .command(
            "commercial.catalog.upsert",
            json!({"sku": "CONS", "label": "Consulting", "description": "", "item_kind": "SERVICE",
                   "uom": null, "hsn_sac": null, "tax_category": null,
                   "price": {"price_list": "BASE", "currency": "INR", "unit_price": "1000",
                             "valid_from": early.clone().max(utc.clone()), "valid_to": null}}),
        )
        .await;

    let aging = world.read("inventory/stock_aging").await;
    let cash = world.read("treasury/cash_positions").await;
    let totals = world
        .read(&format!("commercial/preview_totals?header_id={header}"))
        .await;
    let items = world.read("commercial/list_catalog_items").await;
    let tenant = core_lib::auth::TenantContext {
        user_id: world.owner.to_string(),
        tenant_id: world.tenant.to_string(),
        schema_name: schema_name(world.tenant),
        scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
    };
    let told = core_lib::copilot::tools::invoke(
        &world.registry,
        &tenant,
        "current_datetime",
        json!({}),
        None,
        None,
    )
    .await
    .expect("the tool answers")
    .result
    .expect("a result");
    let late = day_in(&world, zone).await;

    for (what, day) in [
        ("stock aging", &aging["as_of"]),
        ("cash positions", &cash["as_of"]),
        ("a draft with no tax date", &totals["tax"]["tax_date"]),
        ("the assistant's date", &told["date"]),
    ] {
        assert!(
            *day == json!(early) || *day == json!(late),
            "{what}: {day}, in {zone} it is {early}"
        );
    }
    assert_eq!(totals["tax"]["tax_date_source"], "today");
    assert_eq!(told["timezone"], json!(zone));
    // Skipped only when the day turned under the test.
    if early == late && utc == today() {
        let prices = items["items"][0]["prices"].as_array().expect("prices");
        assert_eq!(prices.len(), usize::from(early >= utc), "{zone}: {items}");
    }
    world.finish().await;
}
