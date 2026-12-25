//! One scratch database with one provisioned workspace, for the onboarding
//! database tests (`onboarding_db.rs`). Shared helpers: not every test uses
//! every one.
#![allow(dead_code)]

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_lib::config::{DbTarget, Settings};
use core_lib::db::DbRegistry;
use core_lib::finance::identity::{self, OrganizationTarget, ProvisionCompanyRequest};
use core_lib::workspaces::{schema_name, Preferences, OWNER_SCOPES};
use http_body_util::BodyExt;
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

pub const SECRET: &str = "onboarding-test-secret";

/// One scratch database with one provisioned workspace and its owner.
pub struct World {
    pub admin: DatabaseConnection,
    pub name: String,
    pub registry: Arc<DbRegistry>,
    pub router: axum::Router,
    pub tenant: Uuid,
    pub entity: Uuid,
    pub book: Uuid,
    pub token: String,
    pub owner: Uuid,
}

pub async fn world(country: &str, business_type: &str) -> Option<World> {
    let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
        eprintln!("onboarding_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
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
    let name = format!("lm_ob_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
    let (tenant, entity) =
        provision(&registry, owner, "first-company", country, business_type).await;
    let router = core_lib::app_router_with(Some(registry.clone()));
    let mut world = World {
        admin,
        name,
        registry,
        router,
        tenant,
        entity,
        book: Uuid::nil(),
        token: token_for(owner, tenant),
        owner,
    };
    world.book = id(&world
        .sql("SELECT primary_book_id FROM legal_entity_profile")
        .await[0]["primary_book_id"]);
    Some(world)
}

pub async fn provision(
    registry: &DbRegistry,
    owner: Uuid,
    key: &str,
    country: &str,
    business_type: &str,
) -> (Uuid, Uuid) {
    let currency = if country == "IN" { "INR" } else { "USD" };
    let operation = identity::provision_company(
        registry,
        owner,
        "https://issuer.test",
        key,
        &ProvisionCompanyRequest {
            organization: OrganizationTarget::New {
                name: format!("Group {key}"),
            },
            entity_display_name: format!("Company {key}"),
            preferences: Preferences {
                base_currency: currency.into(),
                country: country.into(),
                fiscal_year_start_month: 4,
                business_type: business_type.into(),
            },
            accounting_timezone: "UTC".into(),
            country_pack_version: None,
        },
    )
    .await
    .expect("provision");
    (
        operation.result_tenant_id.expect("tenant"),
        operation.result_entity_id.expect("entity"),
    )
}

pub fn token_for(user: Uuid, tenant: Uuid) -> String {
    let scopes: Vec<String> = OWNER_SCOPES.iter().map(|s| s.to_string()).collect();
    token_with(user, tenant, &scopes)
}

/// A session token for `user` in `tenant` carrying `scopes`.
pub fn token_with(user: Uuid, tenant: Uuid, scopes: &[String]) -> String {
    let claims = json!({
        "sub": user.to_string(),
        "iat": chrono::Utc::now().timestamp(),
        "exp": chrono::Utc::now().timestamp() + 3600,
        "active_tenant_context": tenant.to_string(),
        "tenant_mappings": [{
            "tenant_id": tenant.to_string(),
            "schema_name": schema_name(tenant),
            "scopes": scopes,
        }],
    });
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .expect("token")
}

pub fn id(value: &Value) -> Uuid {
    Uuid::parse_str(value.as_str().unwrap_or_else(|| panic!("id, got {value}"))).expect("uuid")
}

pub fn today() -> String {
    chrono::Utc::now().date_naive().to_string()
}

impl World {
    pub async fn finish(self) {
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

    pub async fn scoped(&self) -> sea_orm::DatabaseTransaction {
        let tx = self.registry.tenant_pool.begin().await.unwrap();
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            schema_name(self.tenant)
        ))
        .await
        .unwrap();
        tx
    }

    pub async fn sql(&self, query: &str) -> Vec<Value> {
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

    pub async fn exec(&self, query: &str) {
        let tx = self.scoped().await;
        tx.execute_unprepared(query)
            .await
            .unwrap_or_else(|e| panic!("{query}: {e}"));
        tx.commit().await.unwrap();
    }

    pub async fn request(&self, request: Request<Body>) -> (StatusCode, Value) {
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

    pub fn headers(&self, builder: axum::http::request::Builder) -> axum::http::request::Builder {
        builder
            .header("authorization", format!("Bearer {}", self.token))
            .header("x-entity-id", self.entity.to_string())
            .header("x-book-id", self.book.to_string())
    }

    pub async fn try_read(&self, path: &str) -> (StatusCode, Value) {
        let request = self
            .headers(Request::builder().uri(format!("/api/v2/finance/reads/{path}")))
            .body(Body::empty())
            .unwrap();
        self.request(request).await
    }

    pub async fn read(&self, path: &str) -> Value {
        let (status, body) = self.try_read(path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    /// A read whose input travels in the body.
    pub async fn try_read_post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        let request = self
            .headers(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v2/finance/reads/{path}")),
            )
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        self.request(request).await
    }

    pub async fn read_post(&self, path: &str, body: Value) -> Value {
        let (status, body) = self.try_read_post(path, body).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    pub async fn submit_keyed(
        &self,
        operation: &str,
        key: &str,
        payload: Value,
    ) -> (StatusCode, Value) {
        let request = self
            .headers(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v2/finance/commands/{operation}")),
            )
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"idempotency_key": key, "payload": payload}).to_string(),
            ))
            .unwrap();
        self.request(request).await
    }

    pub async fn submit(&self, operation: &str, payload: Value) -> (StatusCode, Value) {
        self.submit_keyed(operation, &Uuid::new_v4().to_string(), payload)
            .await
    }

    pub async fn command(&self, operation: &str, payload: Value) -> Value {
        let (status, body) = self.submit(operation, payload).await;
        assert!(status.is_success(), "{operation}: {status} {body}");
        assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{operation}: {body}");
        body["receipt"]["result"].clone()
    }

    /// A command that must be refused: its reason.
    pub async fn refused(&self, operation: &str, payload: Value) -> String {
        let (status, body) = self.submit(operation, payload).await;
        let state = body["receipt"]["state"].as_str().unwrap_or_default();
        assert!(
            !status.is_success() || state != "SUCCEEDED",
            "{operation} should be refused: {body}"
        );
        body["error"]["reason"]
            .as_str()
            .or_else(|| body["receipt"]["error_reason"].as_str())
            .unwrap_or_else(|| panic!("{operation}: no reason in {body}"))
            .to_string()
    }

    pub async fn party(&self, name: &str, role: &str) -> Uuid {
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

    /// Post a two-line manual journal dated today.
    pub async fn journal(&self, debit: &str, credit: &str, amount: &str) {
        self.command(
            "journal.post",
            json!({"book_id": self.book, "accounting_date": today(), "description": "Test entry",
            "lines": [
                {"account_number": debit, "debit": amount, "credit": "0.0000"},
                {"account_number": credit, "debit": "0.0000", "credit": amount},
            ]}),
        )
        .await;
    }

    /// The chart: number, name, type, parent number.
    pub async fn chart(&self) -> Vec<Value> {
        self.sql(
            "SELECT a.account_number, a.account_name, a.account_type, a.is_active, \
                    p.account_number AS parent \
             FROM chart_of_accounts a \
             LEFT JOIN chart_account_parents h ON h.account_id = a.id \
             LEFT JOIN chart_of_accounts p ON p.id = h.parent_account_id \
             ORDER BY a.account_number",
        )
        .await
    }

    pub async fn account(&self, number: &str) -> Value {
        self.chart()
            .await
            .into_iter()
            .find(|a| a["account_number"] == number)
            .unwrap_or_else(|| panic!("account {number} is not in the chart"))
    }

    pub async fn numbers(&self) -> Vec<String> {
        self.chart()
            .await
            .iter()
            .map(|a| a["account_number"].as_str().unwrap().to_string())
            .collect()
    }

    /// A person the catalog knows, who is in no workspace yet.
    pub async fn person(&self) -> Uuid {
        let id = Uuid::new_v4();
        self.registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{id}','{id}@external.invalid','!external-auth','','')"
            ))
            .await
            .expect("person");
        id
    }

    pub async fn account_id(&self, number: &str) -> Uuid {
        id(&self
            .sql(&format!(
                "SELECT id FROM chart_of_accounts WHERE account_number = '{number}'"
            ))
            .await[0]["id"])
    }

    /// Draft and issue an invoice dated today; its header id.
    pub async fn invoice(&self, party: Uuid, amount: &str) -> Uuid {
        let currency = self
            .sql("SELECT functional_currency FROM legal_entity_profile")
            .await[0]["functional_currency"]
            .as_str()
            .unwrap()
            .to_string();
        let draft = self
            .command(
                "commercial.document.draft",
                json!({"kind": "INVOICE", "party_id": party, "book_id": self.book,
                       "series_id": null, "currency": currency, "payment_terms_id": null,
                       "due_date": today(), "original_header_id": null,
                       "independent_credit_reason": null, "doc_discount_percent": null,
                       "doc_discount_amount": null, "memo": "Work", "source_channel": "WEB",
                       "lines": [{"catalog_item_id": null, "description": "Work", "quantity": "1",
                                  "unit_price": amount, "uom_code": null,
                                  "discount_percent": null, "tax_code": null, "tax_mode": null,
                                  "account_id": null, "dimension_set_id": null,
                                  "source_line_ref": null}]}),
            )
            .await;
        let header = id(&draft["header_id"]);
        self.command(
            "commercial.document.issue",
            json!({"header_id": header, "expected_version": draft["row_version"],
                   "series_id": null, "book_id": self.book, "accounting_date": today(),
                   "issue_date": today(), "approval_id": null, "rate_version_id": null}),
        )
        .await;
        header
    }

    /// Every account's ledger balance (debits less credits) on every date it
    /// has one.
    pub async fn balances_by_date(&self) -> Vec<Value> {
        self.sql(&format!(
            "SELECT account_number, accounting_date::text AS on_date, \
                    SUM(functional_debit - functional_credit)::text AS net \
             FROM book_journal_lines WHERE book_id = '{}' \
             GROUP BY account_number, accounting_date \
             HAVING SUM(functional_debit - functional_credit) <> 0 \
             ORDER BY account_number, accounting_date",
            self.book
        ))
        .await
    }

    /// Every account's ledger balance (debits less credits), as text.
    pub async fn balances(&self) -> std::collections::BTreeMap<String, String> {
        self.sql(&format!(
            "SELECT account_number, SUM(functional_debit - functional_credit)::text AS net \
             FROM book_journal_lines WHERE book_id = '{}' GROUP BY account_number",
            self.book
        ))
        .await
        .into_iter()
        .map(|row| {
            (
                row["account_number"].as_str().unwrap().to_string(),
                row["net"].as_str().unwrap().to_string(),
            )
        })
        .collect()
    }

    /// The receivables and payables still open: side, id and open amount.
    pub async fn open_items(&self) -> Vec<Value> {
        self.sql(
            "SELECT 'AR' AS side, open_item_id::text AS id, open_amount::text AS open_amount \
             FROM ar_open_items WHERE lifecycle = 'OPEN' \
             UNION ALL \
             SELECT 'AP', open_item_id::text, open_amount::text \
             FROM ap_open_items WHERE lifecycle = 'OPEN' \
             ORDER BY 1, 2",
        )
        .await
    }
}
