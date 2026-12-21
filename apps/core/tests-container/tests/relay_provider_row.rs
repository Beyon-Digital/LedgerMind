//! The Copilot relay takes its upstream (address, key, model) from the provider
//! row in the database, so a leaked key is replaced without a restart, a
//! disabled provider stops being used, and the master key can be rotated.
//!
//! One test function: it sets process environment.

mod common;

use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, Request, StatusCode};
use axum::{extract::State, routing::post, Json, Router};
use chrono::Utc;
use common::{create_database, settings_for, start_postgres};
use core_lib::admin::crypto::{SecretBox, PREVIOUS_SECRETS_KEY_ENV, SECRETS_KEY_ENV};
use core_lib::db::DbRegistry;
use http_body_util::BodyExt;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

const SECRET: &str = "relay-row-test-secret";
/// (authorization header, request body) of every call the stub received.
type Seen = Arc<Mutex<Vec<(String, Value)>>>;

async fn stub() -> (String, Seen) {
    async fn complete(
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
        Json(json!({"id": "s", "choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1}}))
    }
    let seen: Seen = Arc::default();
    let app = Router::new()
        .route("/chat/completions", post(complete))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), seen)
}

/// Three fixed 32-byte test keys (every byte 1, 2 or 3), base64.
fn master_key(byte: u8) -> &'static str {
    match byte {
        1 => "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=",
        2 => "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=",
        _ => "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM=",
    }
}

async fn store_key(registry: &DbRegistry, id: Uuid, api_key: &str) {
    let sealed = SecretBox::from_env()
        .unwrap()
        .seal(id.as_bytes(), api_key)
        .unwrap();
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.ai_providers SET secret_ciphertext = decode('{}','hex'), \
             secret_nonce = decode('{}','hex') WHERE id = '{id}'",
            hex(&sealed.ciphertext),
            hex(&sealed.nonce)
        ))
        .await
        .unwrap();
}

async fn call(router: &Router, user: Uuid) -> StatusCode {
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({"sub": user.to_string(), "exp": Utc::now().timestamp() + 3_600}),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap();
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v2/relay/chat/completions")
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::from(
                    json!({"model": "ledgermind-copilot", "messages": [{"role": "user", "content": "hi"}]})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("responds");
    let status = response.status();
    response.into_body().collect().await.unwrap();
    status
}

#[tokio::test]
async fn relay_reads_its_upstream_from_the_provider_row() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let (upstream, seen) = stub().await;
    std::env::set_var("CORE_DEV_AUTH", "1");
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    std::env::set_var("AI_CREDITS_SIGNUP_GRANT", "100");
    std::env::set_var("RELAY_PROVIDER_CODE", "relay-db");
    std::env::set_var("RELAY_RATE_PER_MIN", "100");
    std::env::remove_var("RELAY_UPSTREAM_BASE_URL");
    std::env::remove_var("RELAY_UPSTREAM_API_KEY");
    std::env::set_var(SECRETS_KEY_ENV, master_key(1));

    let name = "relay_row";
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    let catalog_db = format!("{name}_global_catalog");
    let pool_db = format!("{name}_tenant_pool");
    create_database(&base_url, &catalog_db).await;
    create_database(&base_url, &pool_db).await;
    let settings = settings_for(&host, port, &catalog_db, &pool_db);
    let registry = Arc::new(DbRegistry::from_settings(&settings).await.expect("registry"));
    assert!(core_lib::db::bootstrap(&registry).await.unwrap().success);
    let id = Uuid::new_v4();
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.ai_providers (id, code, kind, label, endpoint, model_ids, \
             input_credits_per_1k, output_credits_per_1k) VALUES \
             ('{id}', 'relay-db', 'openai', 'Relay', '{upstream}', ARRAY['db-model'], 1, 2)"
        ))
        .await
        .unwrap();
    store_key(&registry, id, "db-key-one").await;
    let router = core_lib::app_router_with(Some(registry.clone()));
    let user = Uuid::new_v4();
    let last = || seen.lock().unwrap().last().cloned().unwrap();

    // address, key and model come from the row
    assert_eq!(call(&router, user).await, StatusCode::OK);
    assert_eq!(last().0, "Bearer db-key-one");
    assert_eq!(last().1["model"], "db-model");

    // a replaced key is used by the very next call
    store_key(&registry, id, "db-key-two").await;
    assert_eq!(call(&router, user).await, StatusCode::OK);
    assert_eq!(last().0, "Bearer db-key-two");

    // a disabled provider is not used, and the environment does not stand in
    std::env::set_var("RELAY_UPSTREAM_BASE_URL", &upstream);
    std::env::set_var("RELAY_UPSTREAM_API_KEY", "leaked-env-key");
    let before = seen.lock().unwrap().len();
    registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.ai_providers SET enabled = false WHERE id = '{id}'"
        ))
        .await
        .unwrap();
    assert_eq!(call(&router, user).await, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(seen.lock().unwrap().len(), before);
    registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.ai_providers SET enabled = true WHERE id = '{id}'"
        ))
        .await
        .unwrap();

    // master key rotation: old key listed as previous, then re-sealed and dropped
    std::env::set_var(SECRETS_KEY_ENV, master_key(2));
    std::env::set_var(PREVIOUS_SECRETS_KEY_ENV, master_key(1));
    assert_eq!(call(&router, user).await, StatusCode::OK);
    assert_eq!(last().0, "Bearer db-key-two");
    let resealed = core_lib::admin::providers::reseal_with_current_key(&registry)
        .await
        .unwrap();
    assert_eq!(resealed, 1);
    assert_eq!(
        core_lib::admin::providers::reseal_with_current_key(&registry)
            .await
            .unwrap(),
        0
    );
    std::env::remove_var(PREVIOUS_SECRETS_KEY_ENV);
    assert_eq!(call(&router, user).await, StatusCode::OK);
    assert_eq!(last().0, "Bearer db-key-two");

    // a stored key that cannot be opened refuses the call rather than falling back
    std::env::set_var(SECRETS_KEY_ENV, master_key(3));
    let before = seen.lock().unwrap().len();
    assert_eq!(call(&router, user).await, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(seen.lock().unwrap().len(), before);
}
