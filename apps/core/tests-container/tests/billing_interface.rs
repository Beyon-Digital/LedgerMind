//! Task 2 (unified workspaces): the generic credit-grant and entitlement
//! interface, against real Postgres.
//!
//! The interface names no payment provider. A registered billing principal
//! (scope `billing:write`, subject listed in `global_catalog.billing_principals`)
//! grants credits idempotently and sets account entitlements; users, unlisted
//! subjects and tokens without the scope are refused.
//!
//! One test function: it sets process environment (`CORE_DEV_AUTH`,
//! `JWT_SIGNING_SECRET`) for the gate, like the other admin binaries.

mod common;

use std::sync::Arc;

use axum::http::{Request, StatusCode};
use chrono::Utc;
use common::{create_database, settings_for, start_postgres};
use core_lib::copilot::metering;
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use rust_decimal::Decimal;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use std::str::FromStr;
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "billing-interface-secret";

fn token(subject: Uuid, scopes: &[&str]) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({
            "sub": subject.to_string(),
            "exp": Utc::now().timestamp() + 3_600,
            "scopes": scopes,
        }),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    bearer: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(bearer) = bearer {
        request = request.header("authorization", format!("Bearer {bearer}"));
    }
    let response = router
        .clone()
        .oneshot(request.body(axum::body::Body::from(body.to_string())).unwrap())
        .await
        .expect("responds");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn add_user(registry: &DbRegistry, id: Uuid) {
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{id}','{id}@example.test','x','T','U')"
        ))
        .await
        .unwrap();
}

#[tokio::test]
async fn billing_interface_grants_once_and_sets_entitlements() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    std::env::set_var("CORE_DEV_AUTH", "1");
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    // A known signup grant keeps the balance arithmetic exact.
    std::env::set_var("AI_CREDITS_SIGNUP_GRANT", "100");

    let name = "billing_interface";
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    let catalog_db = format!("{name}_global_catalog");
    let pool_db = format!("{name}_tenant_pool");
    create_database(&base_url, &catalog_db).await;
    create_database(&base_url, &pool_db).await;
    let settings = settings_for(&host, port, &catalog_db, &pool_db);
    let registry = Arc::new(DbRegistry::from_settings(&settings).await.expect("registry"));
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    let router = core_lib::app_router_with(Some(registry.clone()));

    let service = Uuid::new_v4();
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.billing_principals (subject) VALUES ('{service}')"
        ))
        .await
        .unwrap();
    let account = Uuid::new_v4();
    add_user(&registry, account).await;
    metering::ensure_account(&registry, account).await.unwrap();

    let svc = token(service, &["billing:write"]);
    let grant = |key: &str, amount: &str| {
        json!({
            "account_id": account.to_string(),
            "amount": amount,
            "idempotency_key": key,
            "reason": "credit pack",
        })
    };

    // grant_adds_credits_once
    let (status, body) = call(&router, "POST", "/api/v2/billing/credit-grants", Some(&svc), grant("k1", "25.5")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outcome"], "granted");
    assert_eq!(body["balance"], "125.500000");

    // replay_same_key_same_amount_is_replayed
    let (status, body) = call(&router, "POST", "/api/v2/billing/credit-grants", Some(&svc), grant("k1", "25.5")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outcome"], "replayed");
    assert_eq!(body["balance"], "125.500000");
    assert_eq!(
        metering::balance(&registry, account).await.unwrap(),
        Decimal::from_str("125.5").unwrap()
    );

    // same_key_different_amount_is_refused
    let (status, _) = call(&router, "POST", "/api/v2/billing/credit-grants", Some(&svc), grant("k1", "30")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        metering::balance(&registry, account).await.unwrap(),
        Decimal::from_str("125.5").unwrap()
    );

    // amount_must_be_positive_decimal
    for bad in ["0", "-5", "abc", ""] {
        let (status, _) = call(&router, "POST", "/api/v2/billing/credit-grants", Some(&svc), grant("kbad", bad)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "amount {bad:?}");
    }

    // user_principal_is_forbidden: a signed-in person, even holding the scope.
    let person = Uuid::new_v4();
    let person_token = token(person, &["billing:write"]);
    let (status, _) = call(&router, "POST", "/api/v2/billing/credit-grants", Some(&person_token), grant("k2", "5")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // missing_scope_is_forbidden: a registered principal without the scope.
    let no_scope = token(service, &["ledger:read"]);
    let (status, _) = call(&router, "POST", "/api/v2/billing/credit-grants", Some(&no_scope), grant("k3", "5")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // no token at all
    let (status, _) = call(&router, "POST", "/api/v2/billing/credit-grants", None, grant("k4", "5")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // entitlement_set_then_read
    assert!(!core_lib::admin::billing_interface::has_entitlement(&registry, account, "cloud_workspace").await.unwrap());
    let uri = format!("/api/v2/billing/entitlements/{account}");
    let (status, body) = call(&router, "PUT", &uri, Some(&svc), json!({"entitlement": "cloud_workspace"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(core_lib::admin::billing_interface::has_entitlement(&registry, account, "cloud_workspace").await.unwrap());

    // expired_entitlement_is_false
    let past = (Utc::now() - chrono::Duration::days(1)).to_rfc3339();
    let (status, _) = call(&router, "PUT", &uri, Some(&svc), json!({"entitlement": "team", "expires_at": past})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!core_lib::admin::billing_interface::has_entitlement(&registry, account, "team").await.unwrap());
}
