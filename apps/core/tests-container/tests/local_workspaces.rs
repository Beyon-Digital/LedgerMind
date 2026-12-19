//! Task 6 (unified workspaces): the local runtime hosts several workspaces.
//!
//! A person creates a second Local workspace through the canonical
//! provision-company command with its own country, currency and fiscal year.
//! The local workspace list and `/auth/tenants` then show both, a renewed
//! session token reaches the new one, and each keeps its own preferences (the
//! original default workspace stays INR, India, April).
//!
//! Real PostgreSQL and the assembled local router (no embedded Postgres).

mod common;

use std::sync::Arc;

use axum::http::{Request, StatusCode};
use common::{create_database, settings_for, start_postgres};
use core_lib::db::DbRegistry;
use core_lib::local::{launch::LocalAuth, local_scopes, LocalContext, LOCAL_ISSUER, LOCAL_USER_ID};
use http_body_util::BodyExt;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use tower::ServiceExt;

const SIGNING_SECRET: &str = "local-workspaces-signing-secret-0123456789";
const LAUNCH_SECRET: &str = "local-workspaces-launch-secret-0123456789";

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    bearer: Option<&str>,
    tenant: Option<&str>,
    launch: bool,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:8480")
        .header("content-type", "application/json");
    if let Some(bearer) = bearer {
        request = request.header("authorization", format!("Bearer {bearer}"));
    }
    if let Some(tenant) = tenant {
        request = request.header("x-tenant-id", tenant);
    }
    if launch {
        request = request.header("x-ledgermind-launch", LAUNCH_SECRET);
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

fn company(key: &str, name: &str, currency: &str, country: &str, month: i32) -> Value {
    json!({
        "idempotency_key": key,
        "payload": {
            "organization": {"kind": "new", "name": format!("{name} Group")},
            "entity_display_name": name,
            "preferences": {
                "base_currency": currency, "country": country,
                "fiscal_year_start_month": month, "business_type": "service",
            },
            "accounting_timezone": "UTC",
        },
    })
}

#[tokio::test]
async fn local_runtime_hosts_several_workspaces_each_with_its_own_preferences() {
    if common::docker_tests_disabled() {
        return;
    }
    let _env_lock = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SIGNING_SECRET);
    std::env::set_var("MEDIA_STORAGE_BACKEND", "local");

    let name = "local_workspaces";
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let catalog_db = format!("{name}_global_catalog");
    let pool_db = format!("{name}_tenant_pool");
    create_database(&base_url, &catalog_db).await;
    create_database(&base_url, &pool_db).await;
    let settings = settings_for(&host, port_raw.parse().unwrap(), &catalog_db, &pool_db);
    let registry = Arc::new(DbRegistry::from_settings(&settings).await.expect("registry"));
    let boot = core_lib::db::bootstrap(&registry).await.expect("bootstrap");
    assert!(boot.success);
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{LOCAL_USER_ID}','local-owner@local.invalid','!local-loopback','Local','Owner') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
    core_lib::local::books::open(&registry, boot.tenant_id)
        .await
        .expect("default workspace books");
    let local = Arc::new(LocalContext {
        data_dir: std::env::temp_dir(),
        web_dir: None,
        port: 8480,
        tenant_id: boot.tenant_id.to_string(),
        schema_name: boot.schema_name.clone(),
        tenant_label: "My books".to_string(),
        user_id: LOCAL_USER_ID.to_string(),
        scopes: local_scopes(),
        issuer: LOCAL_ISSUER.to_string(),
        media_root: std::env::temp_dir(),
        auth: LocalAuth::new(Some(LAUNCH_SECRET)).unwrap(),
    });
    let router = core_lib::app_router_local(Some(registry.clone()), local);

    // A session starts with the default workspace only.
    let (status, body) = call(&router, "POST", "/api/v1/local/session", None, None, true, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let first = body["token"].as_str().unwrap().to_string();
    let (status, body) = call(&router, "GET", "/auth/tenants", Some(&first), None, false, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tenant_mappings"].as_array().unwrap().len(), 1);

    // Create a US / USD / January workspace through the canonical command.
    let (status, body) = call(
        &router,
        "POST",
        "/api/v2/finance/identity/provision-company",
        Some(&first),
        None,
        false,
        Some(company("us-1", "Acme US", "USD", "US", 1)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let new_tenant = body["result_tenant_id"].as_str().expect("tenant id").to_string();

    // The workspace list and /auth/tenants now show both, from the catalog.
    let (status, body) = call(&router, "GET", "/auth/tenants", Some(&first), None, false, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tenant_mappings"].as_array().unwrap().len(), 2, "{body}");

    // Renewing the session gives a token that reaches the new workspace.
    let (status, body) = call(&router, "POST", "/api/v1/local/session/renew", Some(&first), None, false, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let renewed = body["token"].as_str().unwrap().to_string();
    let (status, body) = call(&router, "GET", "/api/v1/local/workspaces", Some(&renewed), None, false, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let listed = body["workspaces"].as_array().unwrap();
    assert_eq!(listed.len(), 2, "{body}");
    assert!(listed.iter().all(|w| w["storage"] == "local"));
    assert!(listed.iter().any(|w| w["tenant_id"] == new_tenant && w["label"] == "Acme US"));

    // The new workspace uses the chosen currency, country and fiscal year.
    let (status, body) = call(&router, "GET", "/api/v1/preferences", Some(&renewed), Some(&new_tenant), false, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["base_currency"], "USD");
    assert_eq!(body["country"], "US");
    assert_eq!(body["fiscal_year_start_month"], 1);

    // The default workspace is untouched: INR, India, April.
    let (status, body) = call(&router, "GET", "/api/v1/preferences", Some(&renewed), None, false, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["base_currency"], "INR");
    assert_eq!(body["country"], "IN");
    assert_eq!(body["fiscal_year_start_month"], 4);

    // A replay of the same creation makes no third workspace.
    let (status, body) = call(
        &router,
        "POST",
        "/api/v2/finance/identity/provision-company",
        Some(&renewed),
        None,
        false,
        Some(company("us-1", "Acme US", "USD", "US", 1)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result_tenant_id"], new_tenant.as_str());
    let (_, body) = call(&router, "GET", "/api/v1/local/workspaces", Some(&renewed), None, false, None).await;
    assert_eq!(body["workspaces"].as_array().unwrap().len(), 2);

    // A renew needs a valid session.
    let (status, _) = call(&router, "POST", "/api/v1/local/session/renew", Some("bogus"), None, false, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
