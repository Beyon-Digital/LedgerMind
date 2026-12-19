//! Task 5 (unified workspaces): a Cloud workspace needs the `cloud_workspace`
//! entitlement when the deployment requires it (off by default, so self-hosted
//! installs are never gated), and the buy-credits link comes from a configured
//! billing service without any payments code in this repository.
//!
//! Real PostgreSQL, a loopback RS256/JWKS issuer and a stub billing service.

mod common;
#[path = "common/issuer.rs"]
mod issuer;

use std::sync::{Arc, Mutex};

use axum::{
    extract::State,
    http::{HeaderMap, Request, StatusCode},
    routing::post,
    Json, Router,
};
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use issuer::{Environment, Issuer};
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

type Seen = Arc<Mutex<Vec<(String, Value)>>>;

/// Stub billing service: records (authorization header, body) and answers with a link.
async fn stub_billing() -> (String, Seen) {
    async fn link(
        State(seen): State<Seen>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        seen.lock().unwrap().push((auth, body));
        Json(json!({"url": "https://checkout.example.test/session/abc"}))
    }
    let seen: Seen = Arc::default();
    let app = Router::new()
        .route("/v1/checkout-links", post(link))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

async fn send(
    router: &axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    idempotency: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json");
    if let Some(key) = idempotency {
        request = request.header("idempotency-key", key);
    }
    let response = router
        .clone()
        .oneshot(
            request
                .body(axum::body::Body::from(
                    body.map(|b| b.to_string()).unwrap_or_default(),
                ))
                .unwrap(),
        )
        .await
        .expect("responds");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn workspace(name: &str) -> Value {
    json!({
        "name": name,
        "preferences": {
            "base_currency": "INR",
            "country": "IN",
            "fiscal_year_start_month": 4,
            "business_type": "service"
        }
    })
}

#[tokio::test]
async fn cloud_workspaces_need_the_entitlement_and_checkout_link_comes_from_the_billing_service() {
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
    let (billing_url, seen) = stub_billing().await;
    let (_container, base_url, host, port) = common::start_postgres().await;
    common::create_database(&base_url, "entitlement_catalog").await;
    common::create_database(&base_url, "entitlement_pool").await;
    let registry = Arc::new(
        DbRegistry::from_settings(&common::settings_for(
            &host,
            port.parse().unwrap(),
            "entitlement_catalog",
            "entitlement_pool",
        ))
        .await
        .expect("registry"),
    );
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    let router = core_lib::app_router_with(Some(registry.clone()));
    // One workspace per owner: each scenario uses its own person.
    let selfhost = Uuid::new_v4();
    let person = Uuid::new_v4();
    let token = issuer.token(json!({"sub": person}));

    // Off by default: self-hosted installs create workspaces freely.
    let selfhost_token = issuer.token(json!({"sub": selfhost}));
    let (status, body) = send(&router, "POST", "/auth/workspaces", &selfhost_token, Some("free-1"), Some(workspace("Free"))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // create_cloud_workspace_without_entitlement_is_402_with_reason
    std::env::set_var("CLOUD_WORKSPACES_REQUIRE_ENTITLEMENT", "on");
    let (status, body) = send(&router, "POST", "/auth/workspaces", &token, Some("gated-1"), Some(workspace("Gated"))).await;
    assert_eq!(status, StatusCode::PAYMENT_REQUIRED, "{body}");
    assert_eq!(body["error"]["code"], "ENTITLEMENT_REQUIRED");
    assert_eq!(body["error"]["entitlement"], "cloud_workspace");

    // with_entitlement_creates
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.account_entitlements (account_id, entitlement, granted_by) \
             VALUES ('{person}', 'cloud_workspace', '{}')",
            Uuid::new_v4()
        ))
        .await
        .unwrap();
    let (status, body) = send(&router, "POST", "/auth/workspaces", &token, Some("gated-2"), Some(workspace("Paid"))).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // The company-provisioning path the apps use is gated the same way.
    let onboarding = Uuid::new_v4();
    let onboarding_token = issuer.token(json!({"sub": onboarding}));
    let company = json!({
        "idempotency_key": "company-1",
        "payload": {
            "organization": {"kind": "new", "name": "Gated Group"},
            "entity_display_name": "Gated Co",
            "preferences": {"base_currency": "INR", "country": "IN",
                            "fiscal_year_start_month": 4, "business_type": "service"},
            "accounting_timezone": "UTC",
        },
    });
    let (status, body) = send(&router, "POST", "/api/v2/finance/identity/provision-company", &onboarding_token, None, Some(company.clone())).await;
    assert_eq!(status, StatusCode::PAYMENT_REQUIRED, "{body}");
    assert_eq!(body["error"]["code"], "ENTITLEMENT_REQUIRED");
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.account_entitlements (account_id, entitlement, granted_by) \
             VALUES ('{onboarding}', 'cloud_workspace', '{}')",
            Uuid::new_v4()
        ))
        .await
        .unwrap();
    let (status, body) = send(&router, "POST", "/api/v2/finance/identity/provision-company", &onboarding_token, None, Some(company)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    std::env::remove_var("CLOUD_WORKSPACES_REQUIRE_ENTITLEMENT");

    // checkout_link_503_when_unconfigured
    let (status, body) = send(&router, "GET", "/api/v2/billing/checkout-link?product=credits_100", &token, None, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "billing_unavailable");

    // checkout_link_returns_url_from_billing_service
    std::env::set_var("BILLING_SERVICE_URL", &billing_url);
    std::env::set_var("BILLING_SERVICE_TOKEN", "svc-token-for-test");
    let (status, body) = send(&router, "GET", "/api/v2/billing/checkout-link?product=credits_100", &token, None, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["url"], "https://checkout.example.test/session/abc");
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "Bearer svc-token-for-test");
        assert_eq!(seen[0].1["account_id"], person.to_string());
        assert_eq!(seen[0].1["product"], "credits_100");
    }

    // a malformed product key never reaches the billing service
    let (status, _) = send(&router, "GET", "/api/v2/billing/checkout-link?product=../../etc", &token, None, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(seen.lock().unwrap().len(), 1);

    // no token, no link
    let (status, _) = send(&router, "GET", "/api/v2/billing/checkout-link?product=credits_100", "bad", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    std::env::remove_var("BILLING_SERVICE_URL");
    std::env::remove_var("BILLING_SERVICE_TOKEN");
}
