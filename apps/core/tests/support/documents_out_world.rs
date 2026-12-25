//! One scratch database with two workspaces, for the `documents_out` DB tests.
#![allow(dead_code)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use core_lib::config::{DbTarget, Settings};
use core_lib::db::DbRegistry;
use core_lib::finance::identity::{self, OrganizationTarget, ProvisionCompanyRequest};
use core_lib::workspaces::{schema_name, Preferences, OWNER_SCOPES};
use http_body_util::BodyExt;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SIGNER: &str = "documents-out-test";
pub const CASES: u32 = 100;
const GSTIN: &str = "29ABCDE1234F1ZW";

// ---------------------------------------------------------------------------
// harness: one scratch database with two workspaces
// ---------------------------------------------------------------------------

pub struct Books {
    pub tenant: Uuid,
    pub entity: Uuid,
    pub book: Uuid,
    pub owner: Uuid,
    pub token: String,
}

pub struct World {
    admin: DatabaseConnection,
    name: String,
    pub registry: Arc<DbRegistry>,
    router: axum::Router,
    seq: AtomicU32,
    pub a: Books,
    pub b: Books,
}

pub fn token(user: Uuid, tenant: Uuid, scopes: &[&str]) -> String {
    let now = chrono::Utc::now().timestamp();
    let claims = json!({
        "sub": user.to_string(), "iat": now, "exp": now + 7200,
        "active_tenant_context": tenant.to_string(),
        "tenant_mappings": [{
            "tenant_id": tenant.to_string(), "schema_name": schema_name(tenant),
            "scopes": scopes,
        }],
    });
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(SIGNER.as_bytes()),
    )
    .expect("token")
}

pub fn id(value: &Value) -> Uuid {
    Uuid::parse_str(value.as_str().unwrap_or_else(|| panic!("id, got {value}"))).expect("uuid")
}

pub fn today() -> chrono::NaiveDate {
    chrono::Utc::now().date_naive()
}

pub async fn world() -> Option<World> {
    let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
        eprintln!("documents_out_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
        return None;
    };
    // Every test writes the same values, so a concurrent set cannot differ.
    std::env::set_var("JWT_SIGNING_SECRET", SIGNER);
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
    let name = format!("lm_do_{}", &Uuid::new_v4().simple().to_string()[..12]);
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
    let mut books = Books {
        tenant,
        entity: operation.result_entity_id.expect("entity"),
        book: Uuid::nil(),
        owner,
        token: token(owner, tenant, OWNER_SCOPES),
    };
    let found = sql(
        registry,
        &books,
        "SELECT primary_book_id FROM legal_entity_profile",
    )
    .await;
    books.book = id(&found[0]["primary_book_id"]);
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

pub async fn sql(registry: &DbRegistry, books: &Books, query: &str) -> Vec<Value> {
    let tx = scoped(registry, books).await;
    let rows = tx
        .query_all(Statement::from_string(
            DatabaseBackend::Postgres,
            // Not an alias a query may use for a column: `to_jsonb(t)` would
            // then be that column, not the row.
            format!("SELECT to_jsonb(whole_row)::text AS j FROM ({query}) whole_row"),
        ))
        .await
        .unwrap_or_else(|e| panic!("{query}: {e}"));
    tx.commit().await.unwrap();
    rows.iter()
        .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
        .collect()
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub bytes: Vec<u8>,
}

impl Answer {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&self.bytes).into_owned()))
    }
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

    pub fn next(&self) -> u32 {
        self.seq.fetch_add(1, Ordering::SeqCst)
    }

    /// The token of someone on the workspace with `role`.
    pub async fn member(&self, books: &Books, role: &str) -> String {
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
                 VALUES ('{user}','{user}@member.test','!external-auth','',''); \
                 INSERT INTO global_catalog.entity_memberships \
                 (entity_id,user_id,role,granted_scopes) \
                 VALUES ('{}','{user}','{role}',ARRAY[{scopes}]::text[])",
                books.entity
            ))
            .await
            .expect("member");
        token(user, books.tenant, OWNER_SCOPES)
    }

    pub async fn sql(&self, books: &Books, query: &str) -> Vec<Value> {
        sql(&self.registry, books, query).await
    }

    pub async fn exec(&self, books: &Books, script: &str) {
        self.try_exec(books, script)
            .await
            .unwrap_or_else(|e| panic!("{script}: {e}"));
    }

    pub async fn try_exec(&self, books: &Books, script: &str) -> Result<(), String> {
        let tx = scoped(&self.registry, books).await;
        tx.execute_unprepared(script)
            .await
            .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())
    }

    pub async fn send(&self, request: Request<Body>) -> Answer {
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("responds");
        Answer {
            status: response.status(),
            headers: response.headers().clone(),
            bytes: response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        }
    }

    pub async fn get(&self, books: &Books, token: &str, path: &str) -> Answer {
        let request = Request::builder()
            .uri(format!("/api/v2/finance/reads/{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("x-entity-id", books.entity.to_string())
            .header("x-book-id", books.book.to_string())
            .body(Body::empty())
            .unwrap();
        self.send(request).await
    }

    pub async fn read(&self, books: &Books, path: &str) -> Value {
        let answer = self.get(books, &books.token, path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.json());
        answer.json()["data"].clone()
    }

    pub async fn command(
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
        let answer = self.send(request).await;
        (answer.status, answer.json())
    }

    /// The result of a command that must succeed.
    pub async fn run(&self, books: &Books, op: &str, payload: Value) -> Value {
        let key = format!("{op}-{}", self.next());
        let (status, body) = self.command(books, &books.token, op, &key, payload).await;
        assert_eq!(status, StatusCode::OK, "{op}: {body}");
        assert_eq!(body["state"], "SUCCEEDED", "{op}: {body}");
        body["receipt"]["result"].clone()
    }

    /// The body of a command that must be refused.
    pub async fn refused(&self, books: &Books, op: &str, payload: Value) -> String {
        let key = format!("{op}-{}", self.next());
        let (status, body) = self.command(books, &books.token, op, &key, payload).await;
        assert!(!status.is_success(), "{op}: {status} {body}");
        body.to_string()
    }

    pub async fn save_profile(&self, books: &Books, mut profile: Value) -> Value {
        let held = self.read(books, "commercial/get_sender_profile").await;
        profile["expected_revision"] = held["revision"].clone();
        self.run(books, "commercial.sender_profile.save", profile)
            .await
    }

    /// A customer with an email address, and a billing address when asked.
    pub async fn customer(&self, books: &Books, name: &str, address: bool) -> Uuid {
        let result = self
            .run(
                books,
                "commercial.party.create",
                json!({"display_name": name, "party_kind": "ORGANIZATION", "external_ref": null,
                       "notes": "", "roles": ["CUSTOMER"], "addresses": [], "channels": [],
                       "tax_identities": []}),
            )
            .await;
        let party = id(&result["party_id"]);
        let entity = books.entity;
        let n = self.next();
        self.exec(
            books,
            &format!(
                "INSERT INTO party_contact_channels (contact_channel_id, entity_id, party_id, \
                 channel, channel_value, is_primary) \
                 VALUES (uuid_generate_v4(), '{entity}', '{party}', 'EMAIL', \
                 'customer{n}@example.test', TRUE)"
            ),
        )
        .await;
        if address {
            self.exec(
                books,
                &format!(
                    "INSERT INTO party_addresses (address_id, entity_id, party_id, address_kind, \
                     line1, city, region, postal_code, country_code) VALUES (uuid_generate_v4(), \
                     '{entity}', '{party}', 'BILLING', '4 Park Street', 'Pune', 'Maharashtra', \
                     '411001', 'IN')"
                ),
            )
            .await;
        }
        party
    }

    pub async fn item(&self, books: &Books, hsn: Option<&str>) -> Uuid {
        let item = Uuid::new_v4();
        let hsn = hsn.map_or("NULL".to_string(), |h| format!("'{h}'"));
        self.exec(
            books,
            &format!(
                "INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label, item_kind, \
                 hsn_sac) VALUES ('{item}', '{}', 'SKU-{}', 'Design work', 'SERVICE', {hsn})",
                books.entity,
                self.next()
            ),
        )
        .await;
        item
    }

    pub async fn draft(&self, books: &Books, kind: &str, party: Uuid, lines: Value) -> (Uuid, i64) {
        let lines: Vec<Value> = lines
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                let mut line = json!({"catalog_item_id": null, "description": "Design",
                    "quantity": "1", "unit_price": "100", "uom_code": null,
                    "discount_percent": null, "tax_code": null, "tax_mode": null,
                    "account_id": null, "dimension_set_id": null, "source_line_ref": null});
                for (k, v) in l.as_object().unwrap() {
                    line[k] = v.clone();
                }
                line
            })
            .collect();
        let draft = self
            .run(
                books,
                "commercial.document.draft",
                json!({"kind": kind, "party_id": party, "book_id": books.book, "series_id": null,
                       "currency": "INR", "payment_terms_id": null, "due_date": today(),
                       "original_header_id": null, "independent_credit_reason": null,
                       "doc_discount_percent": null, "doc_discount_amount": null,
                       "memo": "Thank you", "source_channel": "WEB", "lines": lines}),
            )
            .await;
        (
            id(&draft["header_id"]),
            draft["row_version"].as_i64().unwrap_or(1),
        )
    }

    pub async fn issue(&self, books: &Books, (header, version): (Uuid, i64)) -> Uuid {
        self.run(
            books,
            "commercial.document.issue",
            json!({"header_id": header, "expected_version": version, "series_id": null,
                   "book_id": books.book, "accounting_date": today(), "issue_date": today(),
                   "approval_id": null, "rate_version_id": null}),
        )
        .await;
        header
    }

    pub async fn invoice(&self, books: &Books, party: Uuid, amount: &str) -> Uuid {
        let draft = self
            .draft(books, "INVOICE", party, json!([{"unit_price": amount}]))
            .await;
        self.issue(books, draft).await
    }

    pub async fn pdf(&self, books: &Books, path: &str) -> Vec<u8> {
        let answer = self.get(books, &books.token, path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.json());
        assert_eq!(answer.headers["content-type"], "application/pdf");
        assert_eq!(answer.headers["cache-control"], "no-store");
        assert!(answer.bytes.starts_with(b"%PDF-"));
        answer.bytes
    }

    pub async fn facts(&self, books: &Books, header: Uuid) -> Value {
        self.sql(
            books,
            &format!(
                "SELECT capture_kind, facts, facts_digest FROM commercial_document_presentation \
                 WHERE header_id = '{header}'"
            ),
        )
        .await
        .pop()
        .unwrap_or(Value::Null)
    }
}

pub fn profile() -> Value {
    json!({
        "business_name": "Aster Studio", "address_lines": ["12 MG Road"], "city": "Bengaluru",
        "state": "Karnataka", "postal_code": "560001", "country": "IN", "tax_id": GSTIN,
        "bank": {"account_name": "Aster Studio", "account_number": "001234567890",
                 "bank_name": "HDFC Bank", "routing_code": "HDFC0000001"},
        "upi_id": "aster@okhdfcbank", "reply_to_email": "billing@aster.example",
        "footer_note": "Thank you for your business.",
    })
}

/// Everything sending needs: a gateway nothing listens on (tests hand the lane
/// their own mailbox), an address and a signer. The same for every test, so a
/// concurrent set cannot differ.
pub fn configure_mail() {
    std::env::set_var("MAIL_GATEWAY_URL", "http://127.0.0.1:9");
    std::env::set_var("MAIL_GATEWAY_TOKEN", "gateway");
    std::env::set_var("PUBLIC_APP_URL", "https://books.example");
    std::env::set_var("DOCUMENT_LINK_SECRET", "s".repeat(40));
}

/// Run `case` for `CASES` generated inputs on the test's own runtime.
pub fn check<S: Strategy>(strategy: S, case: impl AsyncFn(S::Value))
where
    S::Value: std::fmt::Debug,
{
    let mut runner = TestRunner::new(Config {
        cases: CASES,
        failure_persistence: None,
        max_shrink_iters: 0,
        ..Config::default()
    });
    runner
        .run(&strategy, |input| {
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(case(input));
            });
            Ok(())
        })
        .unwrap();
}
