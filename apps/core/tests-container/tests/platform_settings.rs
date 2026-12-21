//! Platform settings kept in the database: a platform admin changes the relay
//! limits, billing service and web search keys from the admin API; secrets are
//! write-only and take effect without a restart.
//!
//! One test function: it sets process environment.

mod common;

use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, Request, StatusCode};
use axum::{extract::State, routing::post, Json, Router};
use chrono::Utc;
use common::{create_database, settings_for, start_postgres};
use core_lib::admin::crypto::{PREVIOUS_SECRETS_KEY_ENV, SECRETS_KEY_ENV};
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "platform-settings-secret"; // public-hygiene: allow (dummy test value)
const BASE: &str = "/api/v2/admin/settings";
type Seen = Arc<Mutex<Vec<String>>>;

/// A billing service and a model upstream in one, recording each bearer.
async fn stub() -> (String, Seen) {
    async fn record(State(seen): State<Seen>, headers: HeaderMap) -> Json<Value> {
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        seen.lock().unwrap().push(auth);
        Json(json!({"url": "https://pay.example.test/c/1", "choices": [], "usage": {}}))
    }
    let seen: Seen = Arc::default();
    let app = Router::new()
        .route("/v1/checkout-links", post(record))
        .route("/chat/completions", post(record))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

fn token(subject: Uuid, scopes: &[&str]) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({"sub": subject.to_string(), "exp": Utc::now().timestamp() + 3_600, "scopes": scopes}),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

async fn send(
    router: &Router,
    method: &str,
    uri: &str,
    bearer: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {bearer}"))
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .expect("responds");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// Three fixed 32-byte test keys (every byte 1, 2 or 3), base64.
fn master_key(byte: u8) -> &'static str {
    match byte {
        1 => "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
        2 => "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=",
        _ => "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM=",
    }
}

#[tokio::test]
async fn platform_settings_are_changed_at_run_time() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let (stub_url, seen) = stub().await;
    std::env::set_var("CORE_DEV_AUTH", "1");
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    std::env::set_var("AI_CREDITS_SIGNUP_GRANT", "100");
    std::env::set_var(SECRETS_KEY_ENV, master_key(1));
    std::env::set_var("RELAY_UPSTREAM_BASE_URL", &stub_url);
    std::env::set_var("RELAY_UPSTREAM_API_KEY", "env-model-key"); // public-hygiene: allow (dummy test value)
    std::env::set_var("RELAY_PROVIDER_CODE", "relay-settings");
    std::env::set_var("RELAY_RATE_PER_MIN", "100");
    std::env::set_var("BILLING_SERVICE_URL", &stub_url);
    std::env::set_var("BILLING_SERVICE_TOKEN", "env-billing-token"); // public-hygiene: allow (dummy test value)

    let name = "platform_settings";
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    let catalog_db = format!("{name}_global_catalog");
    let pool_db = format!("{name}_tenant_pool");
    create_database(&base_url, &catalog_db).await;
    create_database(&base_url, &pool_db).await;
    let settings = settings_for(&host, port, &catalog_db, &pool_db);
    let registry = Arc::new(DbRegistry::from_settings(&settings).await.expect("registry"));
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.ai_providers (id, code, kind, label, input_credits_per_1k, \
             output_credits_per_1k) VALUES ('{}', 'relay-settings', 'openai', 'Relay', 1, 2)",
            Uuid::new_v4()
        ))
        .await
        .unwrap();
    let router = core_lib::app_router_with(Some(registry.clone()));
    let admin_id = Uuid::new_v4();
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{admin_id}','{admin_id}@example.test','x','A','D'); \
             INSERT INTO global_catalog.platform_admins (user_id, granted_by) \
             VALUES ('{admin_id}', '{admin_id}')"
        ))
        .await
        .unwrap();
    let admin = token(admin_id, &["platform:admin"]);
    let person = token(Uuid::new_v4(), &["ledger:*"]);
    // a signed-in account, as the desktop app presents it
    let member = token(Uuid::new_v4(), &[]);
    let checkout = "/api/v2/billing/checkout-link?product=credits_small";
    let chat = json!({"model": "ledgermind-copilot", "messages": [{"role": "user", "content": "hi"}]});
    let relay = "/api/v2/relay/chat/completions";
    let last = || seen.lock().unwrap().last().cloned().unwrap_or_default();

    // only a platform admin; every known setting is listed, unset
    let (status, _) = send(&router, "GET", BASE, &person, Value::Null).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = send(&router, "GET", BASE, &admin, Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let keys: Vec<&str> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["key"].as_str())
        .collect();
    assert_eq!(keys, ["relay", "billing_service", "web_search"]);
    assert!(body["items"][0]["value"].is_null());

    // unset means the environment
    let (status, _) = send(&router, "GET", checkout, &member, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(last(), "Bearer env-billing-token");

    // billing service: address and token from the database, never shown back
    let (status, body) = send(
        &router,
        "PUT",
        &format!("{BASE}/billing_service"),
        &admin,
        json!({"value": {"url": stub_url}, "secret": "db-billing-token-9876"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["has_secret"], true);
    assert_eq!(body["secret_hint"], "9876");
    assert!(!body.to_string().contains("db-billing-token"));
    send(&router, "GET", checkout, &member, Value::Null).await;
    assert_eq!(last(), "Bearer db-billing-token-9876");

    // changing the address without a new secret keeps the stored one
    let (status, _) = send(&router, "PUT", &format!("{BASE}/billing_service"), &admin, json!({"value": {"url": stub_url}})).await;
    assert_eq!(status, StatusCode::OK);
    send(&router, "GET", checkout, &member, Value::Null).await;
    assert_eq!(last(), "Bearer db-billing-token-9876");

    // with the secret cleared, the environment token is not sent to a database address
    let (status, _) = send(&router, "PUT", &format!("{BASE}/billing_service"), &admin, json!({"value": {"url": stub_url}, "clear_secret": true})).await;
    assert_eq!(status, StatusCode::OK);
    send(&router, "GET", checkout, &member, Value::Null).await;
    assert_eq!(last(), "");

    // relay limits apply to the next call
    let (status, body) = send(&router, "PUT", &format!("{BASE}/relay"), &admin, json!({"value": {"rate_per_min": 1}})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let user = token(Uuid::new_v4(), &[]);
    let (status, _) = send(&router, "POST", relay, &user, chat.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&router, "POST", relay, &user, chat.clone()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);

    // bad input is refused
    for (key, body) in [
        ("billing_service", json!({"value": {"url": "http://billing.example.test"}})),
        ("billing_service", json!({"value": {"url": "https://user:pw@billing.example.test"}})),
        ("relay", json!({"value": {"rate_per_min": 0}})),
        ("relay", json!({"value": {"surprise": 1}})),
        ("relay", json!({"value": {}, "secret": "not-a-secret-setting"})),
        ("web_search", json!({"value": {"provider": "altavista"}})),
    ] {
        let (status, _) = send(&router, "PUT", &format!("{BASE}/{key}"), &admin, body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{key} {body}");
    }
    let (status, _) = send(&router, "PUT", &format!("{BASE}/nonsense"), &admin, json!({"value": {}})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // master key rotation covers settings secrets too
    send(&router, "PUT", &format!("{BASE}/web_search"), &admin, json!({"value": {"provider": "brave"}, "secret": "brave-key-123456"})).await;
    std::env::set_var(SECRETS_KEY_ENV, master_key(2));
    std::env::set_var(PREVIOUS_SECRETS_KEY_ENV, master_key(1));
    assert_eq!(core_lib::admin::settings::reseal_with_current_key(&registry).await.unwrap(), 1);
    std::env::remove_var(PREVIOUS_SECRETS_KEY_ENV);
    let stored = core_lib::admin::settings::load(&registry, "web_search").await.unwrap().unwrap();
    assert_eq!(stored.secret.unwrap().expose(), "brave-key-123456");

    // removing a setting returns to the environment
    let (status, _) = send(&router, "DELETE", &format!("{BASE}/billing_service"), &admin, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    send(&router, "GET", checkout, &member, Value::Null).await;
    assert_eq!(last(), "Bearer env-billing-token");

    // every change is audited, without secrets
    let (status, body) = send(&router, "GET", "/api/v2/admin/audit?limit=50", &admin, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let text = body.to_string();
    assert!(text.contains("setting.update") && text.contains("setting.delete"), "{text}");
    assert!(!text.contains("db-billing-token") && !text.contains("brave-key"), "{text}");
}
