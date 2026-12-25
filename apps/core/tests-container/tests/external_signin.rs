//! Task 4 (unified workspaces): the first sign-in through the canonical issuer
//! creates the person's catalog account with the signup credit grant, a second
//! sign-in reuses it, a token for the wrong audience creates nothing, and the
//! browser origins we configure (and no others) pass CORS preflight.
//!
//! Real PostgreSQL and an ephemeral loopback RS256/JWKS issuer (Node).

mod common;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use axum::http::{Request, StatusCode};
use core_lib::copilot::metering;
use core_lib::db::DbRegistry;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
use serde_json::{json, Value};
use std::str::FromStr;
use tower::ServiceExt;
use uuid::Uuid;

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
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
            let _ = sender.send(result);
        });
        let line = receiver
            .recv_timeout(Duration::from_secs(15))
            .expect("issuer readiness deadline")
            .expect("read issuer readiness metadata");
        let ready: Value = serde_json::from_str(&line).expect("issuer readiness JSON");
        Self {
            child,
            port: u16::try_from(ready["port"].as_u64().expect("issuer port")).unwrap(),
            url: ready["issuer"].as_str().expect("issuer URL").to_string(),
            audience: ready["audience"].as_str().expect("audience").to_string(),
        }
    }

    fn token(&self, options: Value) -> String {
        let body = options.to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect issuer");
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            stream,
            "POST /__test__/token HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.port,
            body.len(),
            body,
        )
        .expect("request token");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("receive token");
        let (headers, body) = response.split_once("\r\n\r\n").expect("issuer response");
        assert!(headers.starts_with("HTTP/1.1 200 "), "issuer token request failed");
        let body: Value = serde_json::from_str(body).expect("token JSON");
        body["access_token"].as_str().expect("access token").to_string()
    }
}

impl Drop for Issuer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn tenants(router: &axum::Router, token: &str) -> StatusCode {
    router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/auth/tenants")
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .expect("responds")
        .status()
}

/// A REST route that resolves the caller's workspace: the answer's status
/// and body, with or without a workspace named.
async fn preferences(
    router: &axum::Router,
    token: &str,
    workspace: Option<Uuid>,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .method("GET")
        .uri("/api/v1/preferences")
        .header("authorization", format!("Bearer {token}"));
    if let Some(workspace) = workspace {
        request = request.header("x-tenant-id", workspace.to_string());
    }
    let response = router
        .clone()
        .oneshot(request.body(axum::body::Body::empty()).unwrap())
        .await
        .expect("responds");
    let status = response.status();
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn company(registry: &DbRegistry, owner: Uuid, issuer: &str, name: &str) -> Uuid {
    use core_lib::finance::identity::{self, OrganizationTarget, ProvisionCompanyRequest};
    identity::provision_company(
        registry,
        owner,
        issuer,
        &format!("signin-{}", name.replace(' ', "-")),
        &ProvisionCompanyRequest {
            organization: OrganizationTarget::New {
                name: format!("{name} Group"),
            },
            entity_display_name: name.to_string(),
            preferences: core_lib::workspaces::Preferences {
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
    .expect("provision")
    .result_tenant_id
    .expect("tenant")
}

async fn preflight(router: &axum::Router, origin: &str) -> Option<String> {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/auth/tenants")
                .header("origin", origin)
                .header("access-control-request-method", "GET")
                .header("access-control-request-headers", "authorization,x-tenant-id")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .expect("responds");
    response
        .headers()
        .get("access-control-allow-origin")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

async fn count(registry: &DbRegistry, sql: String) -> i64 {
    registry
        .catalog
        .query_one(Statement::from_string(DatabaseBackend::Postgres, sql))
        .await
        .unwrap()
        .unwrap()
        .try_get::<i64>("", "n")
        .unwrap()
}

#[tokio::test]
async fn first_sign_in_creates_one_account_with_the_signup_grant() {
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
        ("AI_CREDITS_SIGNUP_GRANT", "100"),
        (
            "CORE_CORS_ORIGINS",
            "https://ledgerminds.site,http://127.0.0.1:8480",
        ),
        ("MEDIA_STORAGE_BACKEND", "local"),
    ]);
    let (_container, base_url, host, port) = common::start_postgres().await;
    common::create_database(&base_url, "signin_catalog").await;
    common::create_database(&base_url, "signin_pool").await;
    let registry = Arc::new(
        DbRegistry::from_settings(&common::settings_for(
            &host,
            port.parse().unwrap(),
            "signin_catalog",
            "signin_pool",
        ))
        .await
        .expect("registry"),
    );
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    let router = core_lib::app_router_with(Some(registry.clone()));

    // first_token_creates_account_with_signup_grant
    let person = Uuid::new_v4();
    assert_eq!(
        count(&registry, format!("SELECT count(*)::bigint AS n FROM global_catalog.users WHERE id = '{person}'")).await,
        0
    );
    assert_eq!(tenants(&router, &issuer.token(json!({"sub": person}))).await, StatusCode::OK);
    assert_eq!(
        count(&registry, format!("SELECT count(*)::bigint AS n FROM global_catalog.users WHERE id = '{person}'")).await,
        1
    );
    assert_eq!(
        metering::balance(&registry, person).await.unwrap(),
        Decimal::from_str("100").unwrap()
    );

    // second_token_same_subject_reuses_account_no_second_grant
    assert_eq!(tenants(&router, &issuer.token(json!({"sub": person}))).await, StatusCode::OK);
    assert_eq!(
        count(&registry, format!("SELECT count(*)::bigint AS n FROM global_catalog.users WHERE id = '{person}'")).await,
        1
    );
    assert_eq!(
        count(&registry, format!("SELECT count(*)::bigint AS n FROM global_catalog.ai_credit_ledger WHERE user_id = '{person}' AND entry_kind = 'SIGNUP'")).await,
        1
    );
    assert_eq!(
        metering::balance(&registry, person).await.unwrap(),
        Decimal::from_str("100").unwrap()
    );

    // token_with_wrong_audience_is_401 and creates nothing
    let stranger = Uuid::new_v4();
    let wrong = issuer.token(json!({"sub": stranger, "aud": "different-resource"}));
    assert_eq!(tenants(&router, &wrong).await, StatusCode::UNAUTHORIZED);
    assert_eq!(
        count(&registry, format!("SELECT count(*)::bigint AS n FROM global_catalog.users WHERE id = '{stranger}'")).await,
        0
    );

    // cors_allows_configured_origins_and_denies_others
    assert_eq!(
        preflight(&router, "https://ledgerminds.site").await.as_deref(),
        Some("https://ledgerminds.site")
    );
    assert_eq!(
        preflight(&router, "http://127.0.0.1:8480").await.as_deref(),
        Some("http://127.0.0.1:8480")
    );
    assert_eq!(preflight(&router, "https://evil.example").await, None);

    // a_person_in_several_workspaces_must_name_one: with one workspace the
    // REST routes answer as before; with two, a request naming none is
    // refused instead of being answered from the oldest membership.
    let pat = Uuid::new_v4();
    let pat_token = issuer.token(json!({"sub": pat}));
    let first = company(&registry, pat, &issuer.url, "Aster Studio").await;
    let (status, body) = preferences(&router, &pat_token, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let second = company(&registry, pat, &issuer.url, "Birch Books").await;
    let (status, body) = preferences(&router, &pat_token, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(body.contains("workspace_required"), "{body}");
    for workspace in [first, second] {
        let (status, body) = preferences(&router, &pat_token, Some(workspace)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    // The workspace list itself names none and still answers.
    assert_eq!(tenants(&router, &pat_token).await, StatusCode::OK);
    // A suspended workspace does not count: one open workspace is unambiguous.
    registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.legal_entity_directory SET status = 'SUSPENDED' \
             WHERE tenant_id = '{second}'"
        ))
        .await
        .unwrap();
    let (status, body) = preferences(&router, &pat_token, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
