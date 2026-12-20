//! The generic credit-reversal call of the billing interface, against real
//! Postgres: a registered billing principal removes credits from an account,
//! once per idempotency key, never taking the balance below zero.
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

const SECRET: &str = "credit-reversals-secret";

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
async fn credit_reversals_remove_up_to_the_balance_once() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    std::env::set_var("CORE_DEV_AUTH", "1");
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    std::env::set_var("AI_CREDITS_SIGNUP_GRANT", "100");

    let name = "credit_reversals";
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
    let uri = "/api/v2/billing/credit-reversals";
    let reverse = |key: &str, amount: &str| {
        json!({
            "account_id": account.to_string(),
            "amount": amount,
            "idempotency_key": key,
            "reason": "refund",
        })
    };
    let balance = || async { metering::balance(&registry, account).await.unwrap() };

    // reversal_removes_credits
    let (status, body) = call(&router, "POST", uri, Some(&svc), reverse("r1", "40")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outcome"], "reversed");
    assert_eq!(body["removed"], "40.000000");
    assert_eq!(body["balance"], "60.000000");
    assert_eq!(balance().await, Decimal::from_str("60").unwrap());

    // the ledger records it as a negative, append-only adjustment
    let rows = registry
        .catalog
        .query_all(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT entry_kind, amount::text AS amount, memo FROM global_catalog.ai_credit_ledger \
                 WHERE user_id = '{account}' AND entry_kind = 'ADJUST'"
            ),
        ))
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);

    // replay_same_key_changes_nothing
    let (status, body) = call(&router, "POST", uri, Some(&svc), reverse("r1", "40")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outcome"], "replayed");
    assert_eq!(body["removed"], "40.000000");
    assert_eq!(balance().await, Decimal::from_str("60").unwrap());

    // same_key_different_amount_is_refused
    let (status, _) = call(&router, "POST", uri, Some(&svc), reverse("r1", "10")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(balance().await, Decimal::from_str("60").unwrap());

    // more_than_the_balance_removes_only_the_balance
    let (status, body) = call(&router, "POST", uri, Some(&svc), reverse("r2", "500")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outcome"], "reversed");
    assert_eq!(body["removed"], "60.000000");
    assert_eq!(body["balance"], "0.000000");
    assert_eq!(balance().await, Decimal::ZERO);

    // an_empty_balance_has_nothing_to_reverse (and is still recorded once)
    let (status, body) = call(&router, "POST", uri, Some(&svc), reverse("r3", "5")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["outcome"], "nothing_to_reverse");
    assert_eq!(body["removed"], "0.000000");
    assert_eq!(balance().await, Decimal::ZERO);
    let (_, replay) = call(&router, "POST", uri, Some(&svc), reverse("r3", "5")).await;
    assert_eq!(replay["outcome"], "replayed");

    // credits granted afterwards are not touched by an old reversal key
    metering::grant(&registry, account, Decimal::from_str("20").unwrap(), None, "test")
        .await
        .unwrap();
    let (_, replay) = call(&router, "POST", uri, Some(&svc), reverse("r2", "500")).await;
    assert_eq!(replay["outcome"], "replayed");
    assert_eq!(balance().await, Decimal::from_str("20").unwrap());

    // amount_must_be_positive_decimal
    for bad in ["0", "-5", "abc", "", "1e3"] {
        let (status, _) = call(&router, "POST", uri, Some(&svc), reverse("rbad", bad)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "amount {bad:?}");
    }

    // unknown_account_is_404
    let ghost = json!({"account_id": Uuid::new_v4().to_string(), "amount": "1", "idempotency_key": "rg", "reason": ""});
    let (status, _) = call(&router, "POST", uri, Some(&svc), ghost).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // only a registered billing principal with the scope
    let person = token(Uuid::new_v4(), &["billing:write"]);
    let (status, _) = call(&router, "POST", uri, Some(&person), reverse("rp", "1")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let no_scope = token(service, &["ledger:read"]);
    let (status, _) = call(&router, "POST", uri, Some(&no_scope), reverse("rs", "1")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&router, "POST", uri, None, reverse("rn", "1")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(balance().await, Decimal::from_str("20").unwrap());
}
