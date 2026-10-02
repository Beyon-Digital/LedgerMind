//! Contacts REST surface — CRUD over tenant-scoped `contacts` rows:
//! kind filtering, soft-deactivate, unknown-id 404s, validation, scope
//! gates, and cross-tenant invisibility.

mod common;

use common::{create_database, settings_for, start_postgres};
use http_body_util::BodyExt;
use sea_orm::ConnectionTrait;
use serde_json::Value;
use std::sync::Arc;

const SECRET: &str = "contacts-integration-secret";

fn mint(tenant_id: &str, schema: &str, scopes: &[&str]) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &serde_json::json!({
            "sub": "user-contacts",
            "exp": chrono::Utc::now().timestamp() + 86_400,
            "active_tenant_context": tenant_id,
            "tenant_mappings": [{
                "tenant_id": tenant_id,
                "schema_name": schema,
                "scopes": scopes,
            }],
        }),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

async fn call(
    router: &axum::Router,
    method: &str,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (axum::http::StatusCode, Value) {
    use tower::ServiceExt;
    let builder = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"));
    let builder = if body.is_some() {
        builder.header("content-type", "application/json")
    } else {
        builder
    };
    let response = router
        .clone()
        .oneshot(
            builder
                .body(match body {
                    Some(json) => axum::body::Body::from(json.to_string()),
                    None => axum::body::Body::empty(),
                })
                .unwrap(),
        )
        .await
        .expect("responds");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

async fn provision(registry: &core_lib::db::DbRegistry, tenant: uuid::Uuid, schema: &str) {
    ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant}', 'Contacts Tenant', 'STARTUP_POOL', '{schema}')"
        ),
    )
    .await
    .unwrap();
    let provisioned = core_lib::db::provision_startup_pool_tenant(registry, tenant, schema)
        .await
        .unwrap();
    assert!(provisioned.success);
}

#[tokio::test]
async fn contacts_crud_is_tenant_scoped() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "contacts_global_catalog").await;
    create_database(&base_url, "contacts_tenant_pool").await;

    let settings = settings_for(
        &host,
        port,
        "contacts_global_catalog",
        "contacts_tenant_pool",
    );
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    let bootstrap = core_lib::db::bootstrap(&registry).await.expect("bootstrap");
    assert!(bootstrap.success);

    let tenant_a = uuid::Uuid::new_v4();
    provision(&registry, tenant_a, "tenant_contacts_a").await;
    let tenant_b = uuid::Uuid::new_v4();
    provision(&registry, tenant_b, "tenant_contacts_b").await;

    let router = core_lib::app_router_with(Some(registry));
    let rw = mint(
        &tenant_a.to_string(),
        "tenant_contacts_a",
        &["ledger:read", "ledger:write"],
    );

    // --- Create CUSTOMER + VENDOR -------------------------------------------
    let (status, body) = call(
        &router,
        "POST",
        "/api/v1/contacts",
        &rw,
        Some(serde_json::json!({
            "kind": "CUSTOMER", "name": "Ada", "email": "ada@example.com",
        })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    let ada = body["contact"].clone();
    assert_eq!(ada["kind"], "CUSTOMER");
    assert_eq!(ada["name"], "Ada");
    assert_eq!(ada["is_active"], true);
    let ada_id = ada["id"].as_str().unwrap().to_string();

    let (status, body) = call(
        &router,
        "POST",
        "/api/v1/contacts",
        &rw,
        Some(serde_json::json!({"kind": "vendor", "name": "Bob"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    assert_eq!(body["contact"]["kind"], "VENDOR");

    // --- List: kind filter + unfiltered --------------------------------------
    let (status, body) = call(&router, "GET", "/api/v1/contacts?kind=CUSTOMER", &rw, None).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    let customers = body["contacts"].as_array().unwrap();
    assert_eq!(customers.len(), 1);
    assert_eq!(customers[0]["id"], ada_id);

    let (_, body) = call(&router, "GET", "/api/v1/contacts", &rw, None).await;
    assert_eq!(body["contacts"].as_array().unwrap().len(), 2);

    // --- Patch: partial fields only ------------------------------------------
    let (status, body) = call(
        &router,
        "PATCH",
        &format!("/api/v1/contacts/{ada_id}"),
        &rw,
        Some(serde_json::json!({"name": "Ada Lovelace", "phone": "+1 555"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["contact"]["name"], "Ada Lovelace");
    assert_eq!(body["contact"]["phone"], "+1 555");
    assert_eq!(body["contact"]["email"], "ada@example.com");

    // --- Unknown / malformed ids ----------------------------------------------
    let (status, _) = call(
        &router,
        "PATCH",
        &format!("/api/v1/contacts/{}", uuid::Uuid::new_v4()),
        &rw,
        Some(serde_json::json!({"name": "ghost"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND);
    let (status, body) = call(
        &router,
        "PATCH",
        "/api/v1/contacts/not-a-uuid",
        &rw,
        Some(serde_json::json!({"name": "ghost"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "BAD_USER_INPUT");

    // --- Validation ------------------------------------------------------------
    let (status, body) = call(
        &router,
        "POST",
        "/api/v1/contacts",
        &rw,
        Some(serde_json::json!({"kind": "SUPPLIER", "name": "bad"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "BAD_USER_INPUT");

    // --- Scope gate: read-only token cannot write -----------------------------
    let ro = mint(&tenant_a.to_string(), "tenant_contacts_a", &["ledger:read"]);
    let (status, body) = call(
        &router,
        "POST",
        "/api/v1/contacts",
        &ro,
        Some(serde_json::json!({"kind": "CUSTOMER", "name": "Denied"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "FORBIDDEN");

    // --- Soft delete keeps the row reachable ------------------------------------
    let (status, body) = call(
        &router,
        "DELETE",
        &format!("/api/v1/contacts/{ada_id}"),
        &rw,
        None,
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["contact"]["is_active"], false);
    let (_, body) = call(&router, "GET", "/api/v1/contacts?kind=CUSTOMER", &rw, None).await;
    assert_eq!(body["contacts"][0]["is_active"], false);

    // --- Tenant isolation: B's scope never sees A's rows ------------------------
    let rw_b = mint(
        &tenant_b.to_string(),
        "tenant_contacts_b",
        &["ledger:read", "ledger:write"],
    );
    let (status, body) = call(&router, "GET", "/api/v1/contacts", &rw_b, None).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["contacts"].as_array().unwrap().len(), 0);
    let (status, _) = call(
        &router,
        "PATCH",
        &format!("/api/v1/contacts/{ada_id}"),
        &rw_b,
        Some(serde_json::json!({"name": "cross-tenant"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND);
}
