//! Canonical SSO catalog onboarding must precede tenant membership, while
//! financial authorization must continue to require that membership.
//!
//! The assembled production API uses real PostgreSQL and an ephemeral,
//! loopback RS256/JWKS issuer. Every user action goes through HTTP handlers;
//! no tenant, membership, book, or calendar is seeded by this fixture.

mod common;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use axum::http::{Request, StatusCode};
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const ENTITIES: &str = "/api/v2/finance/identity/entities";
const PROVISION: &str = "/api/v2/finance/identity/provision-company";
const CAPABILITIES: &str = "/api/v2/finance/capabilities";
const BOOKS: &str = "/api/v2/finance/reads/core/books";

/// Restore process configuration even on an assertion failure. This binary
/// has one test, and holds the core env lock until the router is dropped.
struct Environment(Vec<(&'static str, Option<OsString>)>);

impl Environment {
    fn set(values: &[(&'static str, &str)]) -> Self {
        let saved = values
            .iter()
            .map(|(key, _)| (*key, std::env::var_os(key)))
            .collect();
        for (key, value) in values {
            std::env::set_var(key, value);
        }
        Self(saved)
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        for (key, value) in self.0.drain(..) {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

struct Issuer {
    child: Child,
    port: u16,
    url: String,
    audience: String,
}

impl Issuer {
    fn start() -> Self {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/ledger-studio-issuer.cjs");
        let mut child = Command::new("node")
            .arg(script)
            .args(["--port", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start synthetic loopback issuer (Node is required)");
        let stdout = child.stdout.take().expect("issuer stdout");
        let mut issuer = Self {
            child,
            port: 0,
            url: String::new(),
            audience: String::new(),
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
            let _ = sender.send(result);
        });
        let line = receiver
            .recv_timeout(Duration::from_secs(15))
            .expect("issuer readiness deadline")
            .expect("read issuer public readiness metadata");
        let ready: Value = serde_json::from_str(&line).expect("issuer readiness JSON");
        issuer.port = u16::try_from(ready["port"].as_u64().expect("issuer port"))
            .expect("valid loopback port");
        issuer.url = ready["issuer"].as_str().expect("issuer URL").to_string();
        issuer.audience = ready["audience"]
            .as_str()
            .expect("issuer audience")
            .to_string();
        assert_eq!(issuer.url, format!("http://127.0.0.1:{}", issuer.port));
        issuer
    }

    /// Synthetic bearer values remain in memory and are never printed.
    fn token(&self, options: Value) -> String {
        let body = options.to_string();
        let mut stream =
            TcpStream::connect(("127.0.0.1", self.port)).expect("connect synthetic issuer");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            stream,
            "POST /__test__/token HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.port,
            body.len(),
            body,
        )
        .expect("request in-memory synthetic token");
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .expect("receive synthetic token");
        let (headers, body) = response
            .split_once("\r\n\r\n")
            .expect("issuer HTTP response");
        assert!(
            headers.starts_with("HTTP/1.1 200 "),
            "issuer token request failed"
        );
        let body: Value = serde_json::from_str(body).expect("issuer token response JSON");
        body["access_token"]
            .as_str()
            .expect("synthetic access token")
            .to_string()
    }
}

impl Drop for Issuer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Copy)]
struct Scope {
    tenant: Uuid,
    entity: Uuid,
    book: Option<Uuid>,
}

async fn request(
    router: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    scope: Option<Scope>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    if let Some(scope) = scope {
        builder = builder
            .header("x-tenant-id", scope.tenant.to_string())
            .header("x-entity-id", scope.entity.to_string());
        if let Some(book) = scope.book {
            builder = builder.header("x-book-id", book.to_string());
        }
    }
    let response = router
        .clone()
        .oneshot(
            builder
                .header("content-type", "application/json")
                .body(axum::body::Body::from(
                    body.map(|body| body.to_string()).unwrap_or_default(),
                ))
                .unwrap(),
        )
        .await
        .expect("assembled API responds");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).expect("v2 JSON response"),
    )
}

fn assert_error(result: &(StatusCode, Value), status: StatusCode, code: &str) {
    assert_eq!(result.0, status, "v2 response: {}", result.1);
    assert_eq!(result.1["error"]["code"], code);
    for field in ["reason", "next_action"] {
        assert!(
            result.1["error"][field]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "structured v2 error needs {field}"
        );
    }
}

fn uuid(body: &Value, field: &str) -> Uuid {
    Uuid::parse_str(body[field].as_str().expect("UUID response field")).unwrap()
}

fn company(key: &str, name: &str, organization: Value) -> Value {
    json!({
        "idempotency_key": key,
        "payload": {
            "organization": organization,
            "entity_display_name": name,
            "preferences": {
                "base_currency": "USD", "country": "US",
                "fiscal_year_start_month": 1, "business_type": "service",
            },
            "accounting_timezone": "UTC",
        },
    })
}

async fn catalog_snapshot(registry: &DbRegistry) -> Value {
    registry
        .catalog
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT jsonb_build_object(\
              'users',(SELECT count(*) FROM global_catalog.users),\
              'profiles',(SELECT count(*) FROM global_catalog.external_identity_profiles),\
              'organizations',(SELECT count(*) FROM global_catalog.organizations),\
              'organization_memberships',(SELECT count(*) FROM global_catalog.organization_memberships),\
              'tenants',(SELECT count(*) FROM global_catalog.tenants),\
              'entities',(SELECT count(*) FROM global_catalog.legal_entity_directory),\
              'entity_memberships',(SELECT count(*) FROM global_catalog.entity_memberships),\
              'assignments',(SELECT count(*) FROM global_catalog.tenant_assignments),\
              'operations',(SELECT count(*) FROM global_catalog.provisioning_operations)\
             ) AS snapshot".to_string(),
        ))
        .await
        .unwrap()
        .expect("catalog snapshot")
        .try_get("", "snapshot")
        .unwrap()
}

async fn assignments(registry: &DbRegistry, user: Uuid) -> i64 {
    registry
        .catalog
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT count(*) AS count FROM global_catalog.tenant_assignments WHERE user_id=$1",
            [user.into()],
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get("", "count")
        .unwrap()
}

async fn assert_issuer_binding(registry: &DbRegistry, user: Uuid, issuer: &str) {
    let row = registry
        .catalog
        .query_one(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT p.issuer, (SELECT count(*) FROM global_catalog.provisioning_operations o \
             WHERE o.requester_identity=p.user_id AND o.requester_issuer<>p.issuer) AS mismatches \
             FROM global_catalog.external_identity_profiles p WHERE p.user_id=$1",
            [user.into()],
        ))
        .await
        .unwrap()
        .expect("provisioned external profile");
    assert_eq!(row.try_get::<String>("", "issuer").unwrap(), issuer);
    assert_eq!(row.try_get::<i64>("", "mismatches").unwrap(), 0);
}

async fn primary_book(router: &axum::Router, token: &str, scope: Scope) -> Uuid {
    let (status, books) = request(router, "GET", BOOKS, Some(token), Some(scope), None).await;
    assert_eq!(status, StatusCode::OK, "books: {books}");
    let items = books["data"]["items"].as_array().expect("books list");
    assert_eq!(
        items.len(),
        1,
        "provisioning creates one canonical primary book"
    );
    assert_eq!(items[0]["kind"], "PRIMARY");
    assert_eq!(items[0]["lifecycle"], "ACTIVE");
    let book = uuid(&items[0], "id");
    let scope = Scope {
        book: Some(book),
        ..scope
    };
    let (status, calendar) = request(
        router,
        "GET",
        "/api/v2/finance/reads/core/fiscal_periods",
        Some(token),
        Some(scope),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "calendar: {calendar}");
    let periods = calendar["data"]["items"]
        .as_array()
        .expect("fiscal periods list");
    assert_eq!(periods.len(), 12);
    assert!(periods.iter().all(|period| period["state"] == "OPEN"));
    book
}

#[tokio::test]
async fn canonical_first_company_onboarding_preserves_authorization_and_tenant_isolation() {
    if common::docker_tests_disabled() {
        return;
    }
    let _env_lock = core_lib::tests_env_lock().await;
    let issuer = Issuer::start();
    let jwks = format!("{}/.well-known/jwks.json", issuer.url);
    let _environment = Environment::set(&[
        (core_lib::auth::AUTH_SERVICE_ISSUER_ENV, &issuer.url),
        (core_lib::auth::AUTH_SERVICE_AUDIENCE_ENV, &issuer.audience),
        (core_lib::auth::AUTH_SERVICE_JWKS_ENV, &jwks),
        ("MEDIA_STORAGE_BACKEND", "local"),
    ]);
    let (_container, base_url, host, port) = common::start_postgres().await;
    common::create_database(&base_url, "canonical_catalog").await;
    common::create_database(&base_url, "canonical_pool").await;
    let registry = Arc::new(
        DbRegistry::from_settings(&common::settings_for(
            &host,
            port.parse().unwrap(),
            "canonical_catalog",
            "canonical_pool",
        ))
        .await
        .expect("canonical registry"),
    );
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    let router = core_lib::app_router_with(Some(registry.clone()));
    let actor_a = Uuid::new_v4();
    let actor_b = Uuid::new_v4();
    let token_a =
        issuer.token(json!({"sub": actor_a, "scopes": core_lib::workspaces::OWNER_SCOPES}));
    let token_b =
        issuer.token(json!({"sub": actor_b, "scopes": core_lib::workspaces::OWNER_SCOPES}));
    assert_eq!(assignments(&registry, actor_a).await, 0);
    assert_eq!(assignments(&registry, actor_b).await, 0);

    let initial = catalog_snapshot(&registry).await;
    let first_request = company(
        "canonical-first",
        "Canonical First",
        json!({"kind":"new","name":"Canonical Group"}),
    );
    let bad_tokens = [
        None,
        Some("synthetic-invalid-token".to_string()),
        Some(issuer.token(json!({"sub":actor_a,"aud":"different-resource"}))),
        Some(issuer.token(json!({"sub":actor_a,"iss":"http://127.0.0.1/untrusted-issuer"}))),
        Some(issuer.token(json!({"sub":actor_a,"expires_in_seconds":-300}))),
    ];
    for token in &bad_tokens {
        for (method, path, body) in [
            ("GET", ENTITIES, None),
            ("POST", PROVISION, Some(first_request.clone())),
        ] {
            let result = request(&router, method, path, token.as_deref(), None, body).await;
            assert_error(&result, StatusCode::UNAUTHORIZED, "UNAUTHENTICATED");
        }
    }
    let malformed = issuer.token(json!({"sub":"not-a-uuid","allow_invalid_subject":true}));
    let result = request(&router, "GET", ENTITIES, Some(&malformed), None, None).await;
    assert_error(&result, StatusCode::FORBIDDEN, "FORBIDDEN");
    assert_eq!(
        catalog_snapshot(&registry).await,
        initial,
        "authentication rejection has no catalog effects"
    );

    // A valid canonical identity has no tenant yet. Only catalog discovery
    // and provisioning are available; financial resolution still fails closed.
    for token in [&token_a, &token_b] {
        let (status, directory) = request(&router, "GET", ENTITIES, Some(token), None, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(directory["items"], json!([]));
        let result = request(&router, "GET", CAPABILITIES, Some(token), None, None).await;
        assert_error(&result, StatusCode::FORBIDDEN, "FORBIDDEN");
    }
    assert_eq!(
        catalog_snapshot(&registry).await,
        initial,
        "discovery creates no membership"
    );
    let (status, first) = request(
        &router,
        "POST",
        PROVISION,
        Some(&token_a),
        None,
        Some(first_request.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "first company: {first}");
    assert_eq!(first["state"], "ACTIVE");
    let first_scope = Scope {
        tenant: uuid(&first, "result_tenant_id"),
        entity: uuid(&first, "result_entity_id"),
        book: None,
    };
    assert_eq!(assignments(&registry, actor_a).await, 1);
    assert_issuer_binding(&registry, actor_a, &issuer.url).await;
    let (status, replay) = request(
        &router,
        "POST",
        PROVISION,
        Some(&token_a),
        None,
        Some(first_request),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        replay, first,
        "same original bearer and key replay one operation"
    );
    let first_book = primary_book(&router, &token_a, first_scope).await;
    let first_scope = Scope {
        book: Some(first_book),
        ..first_scope
    };
    let (status, entity) = request(
        &router,
        "GET",
        "/api/v2/finance/identity/entity",
        Some(&token_a),
        Some(first_scope),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(uuid(&entity, "entity_id"), first_scope.entity);
    let (status, capabilities) = request(
        &router,
        "GET",
        CAPABILITIES,
        Some(&token_a),
        Some(first_scope),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "capabilities: {capabilities}");
    assert_eq!(
        uuid(&capabilities["scope"], "tenant_id"),
        first_scope.tenant
    );
    assert_eq!(capabilities["scope"]["role"], "COMPANY_OWNER");

    let status_path = format!(
        "/api/v2/finance/identity/provisioning/{}",
        uuid(&first, "id")
    );
    let (status, operation) =
        request(&router, "GET", &status_path, Some(&token_a), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(operation, first);
    let before_foreign_requests = catalog_snapshot(&registry).await;
    for (method, path, body, scope) in [
        ("GET", status_path.clone(), None, None),
        ("POST", format!("{status_path}/resume"), None, None),
        ("GET", CAPABILITIES.to_string(), None, Some(first_scope)),
        ("GET", BOOKS.to_string(), None, Some(first_scope)),
        (
            "POST",
            PROVISION.to_string(),
            Some(company(
                "foreign-company",
                "Denied Company",
                json!({
                    "kind":"existing", "organization_id": first["result_organization_id"],
                }),
            )),
            None,
        ),
    ] {
        let result = request(&router, method, &path, Some(&token_b), scope, body).await;
        assert_error(&result, StatusCode::FORBIDDEN, "FORBIDDEN");
    }
    let (status, directory) = request(
        &router,
        "GET",
        ENTITIES,
        Some(&token_b),
        Some(first_scope),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        directory["items"],
        json!([]),
        "tenant headers grant no catalog visibility"
    );
    assert_eq!(
        catalog_snapshot(&registry).await,
        before_foreign_requests,
        "foreign requests create no users, memberships, tenants, or operations"
    );
    assert_eq!(assignments(&registry, actor_b).await, 0);

    // Adding a second company requires neither a refreshed token nor a fake
    // tenant mapping. The issuer binding must remain the real verified issuer.
    let second_request = company(
        "canonical-second",
        "Canonical Second",
        json!({
            "kind":"existing", "organization_id": first["result_organization_id"],
        }),
    );
    let (status, second) = request(
        &router,
        "POST",
        PROVISION,
        Some(&token_a),
        Some(first_scope),
        Some(second_request),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "second company: {second}");
    assert_eq!(second["state"], "ACTIVE");
    let second_scope = Scope {
        tenant: uuid(&second, "result_tenant_id"),
        entity: uuid(&second, "result_entity_id"),
        book: None,
    };
    assert_ne!(first_scope.tenant, second_scope.tenant);
    assert_ne!(first_scope.entity, second_scope.entity);
    let second_book = primary_book(&router, &token_a, second_scope).await;
    assert_ne!(first_book, second_book);
    assert_eq!(assignments(&registry, actor_a).await, 2);
    assert_issuer_binding(&registry, actor_a, &issuer.url).await;
    let (status, directory) = request(&router, "GET", ENTITIES, Some(&token_a), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(directory["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        primary_book(
            &router,
            &token_a,
            Scope {
                book: None,
                ..first_scope
            }
        )
        .await,
        first_book,
        "original tenant keeps its original book"
    );
    for scope in [
        Scope {
            entity: second_scope.entity,
            ..first_scope
        },
        Scope {
            book: Some(second_book),
            ..first_scope
        },
    ] {
        let result = request(&router, "GET", BOOKS, Some(&token_a), Some(scope), None).await;
        assert_error(&result, StatusCode::NOT_FOUND, "RESOURCE_NOT_FOUND");
    }
    // Token scopes still intersect catalog scopes after catalog onboarding.
    let read_only = issuer.token(json!({"sub":actor_a,"scopes":["workspace:read"]}));
    let (status, capabilities) = request(
        &router,
        "GET",
        CAPABILITIES,
        Some(&read_only),
        Some(first_scope),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let journal_post = capabilities["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|operation| operation["operation"] == "journal.post")
        .expect("journal capability");
    assert_eq!(
        journal_post["available"], false,
        "catalog membership does not invent token scopes"
    );
    let before_denied = request(
        &router,
        "GET",
        "/api/v2/finance/reads/core/journals",
        Some(&token_a),
        Some(first_scope),
        None,
    )
    .await;
    assert_eq!(before_denied.0, StatusCode::OK);
    let denied_post = request(
        &router,
        "POST",
        "/api/v2/finance/commands/journal.post",
        Some(&read_only),
        Some(first_scope),
        Some(
            json!({"idempotency_key":"narrow-token-cannot-post", "payload": {
                "book_id": first_book,
                "accounting_date": chrono::Utc::now().date_naive().to_string(),
                "description":"Rejected scope escalation", "lines":[
                    {"account_number":"1000", "debit":"1.0000", "credit":"0.0000"},
                    {"account_number":"4000", "debit":"0.0000", "credit":"1.0000"}
                ]
            }}),
        ),
    )
    .await;
    assert_error(&denied_post, StatusCode::FORBIDDEN, "FORBIDDEN");
    let after_denied = request(
        &router,
        "GET",
        "/api/v2/finance/reads/core/journals",
        Some(&token_a),
        Some(first_scope),
        None,
    )
    .await;
    assert_eq!(
        after_denied, before_denied,
        "denied write has no journal effect"
    );
}
