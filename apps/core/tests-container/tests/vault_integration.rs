//! Vault integration (task 6.1 / Property 14) — cross-tenant denial and
//! success shape against a live container, exercising the full stack:
//! JWT → guards → routing (`search_path`) → ownership lookup → SAS minting.
//!
//! The account-key SAS path signs offline (HMAC), so dummy-but-base64-valid
//! credentials drive real issuance with no Azure network calls.

mod common;

use common::{create_database, settings_for, start_postgres};
use http_body_util::BodyExt;
use sea_orm::ConnectionTrait;
use serde_json::Value;
use std::sync::Arc;

const SECRET: &str = "vault-integration-secret";
const ACCOUNT_NAME: &str = "vaulttestacct";
const ACCOUNT_URL: &str = "https://vaulttestacct.blob.core.windows.net";
// Valid base64 ("test-key") — HMAC signing decodes it; no Azure call happens.
const ACCOUNT_KEY: &str = "dGVzdC1rZXk=";

fn mint(tenant_id: &str, schema: &str) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &serde_json::json!({
            "sub": "user-vault",
            "exp": chrono::Utc::now().timestamp() + 86_400,
            "active_tenant_context": tenant_id,
            "tenant_mappings": [{
                "tenant_id": tenant_id,
                "schema_name": schema,
                "scopes": ["ledger:read"],
            }],
        }),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

async fn post(router: &axum::Router, query: &str, variables: Value, token: &str) -> Value {
    use tower::ServiceExt;
    let response = router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method(axum::http::Method::POST)
                .uri("/graphql")
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::from(
                    serde_json::json!({"query": query, "variables": variables}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("responds");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).expect("JSON")
}

fn vault_query() -> &'static str {
    "query($t: ID!, $d: ID!) { \
       getPrivateDocumentUrl(tenantId: $t, documentId: $d) { \
         documentId authorizedUrl expiresAt } }"
}

#[tokio::test]
async fn vault_cross_tenant_denial_and_own_document_success() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    std::env::set_var(
        core_lib::vault::AZURE_STORAGE_ACCOUNT_NAME_ENV,
        ACCOUNT_NAME,
    );
    std::env::set_var(core_lib::vault::AZURE_STORAGE_ACCOUNT_URL_ENV, ACCOUNT_URL);
    std::env::set_var(core_lib::vault::AZURE_STORAGE_ACCOUNT_KEY_ENV, ACCOUNT_KEY);

    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "vault_global_catalog").await;
    create_database(&base_url, "vault_tenant_pool").await;

    let settings = settings_for(&host, port, "vault_global_catalog", "vault_tenant_pool");
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    let bootstrap = core_lib::db::bootstrap(&registry).await.expect("bootstrap");
    assert!(bootstrap.success);

    // Provision tenants A and B; seed `tenant_documents` visible only to A,
    // plus one row visible only to B.
    let tenant_a = uuid::Uuid::new_v4();
    let tenant_b = uuid::Uuid::new_v4();
    ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) VALUES \
             ('{tenant_a}', 'Vault A', 'STARTUP_POOL', 'tenant_vault_a'), \
             ('{tenant_b}', 'Vault B', 'STARTUP_POOL', 'tenant_vault_b')"
        ),
    )
    .await
    .unwrap();
    let dedicated = registry.dedicated_tenant_pool_connection().await.unwrap();
    for (tenant_id, schema) in [(tenant_a, "tenant_vault_a"), (tenant_b, "tenant_vault_b")] {
        let provisioned = core_lib::db::provision_startup_pool_tenant(&registry, tenant_id, schema)
            .await
            .unwrap();
        assert!(provisioned.success, "{schema}");
    }

    let owned_by_a = uuid::Uuid::new_v4();
    let owned_by_b = uuid::Uuid::new_v4();
    ConnectionTrait::execute_unprepared(
        &dedicated,
        &format!(
            r#"INSERT INTO "tenant_vault_a".tenant_documents (document_id, blob_container, blob_path)
               VALUES ('{owned_by_a}', 'docs', 'reports/q1.pdf')"#
        ),
    )
    .await
    .unwrap();
    ConnectionTrait::execute_unprepared(
        &dedicated,
        &format!(
            r#"INSERT INTO "tenant_vault_b".tenant_documents (document_id, blob_container, blob_path)
               VALUES ('{owned_by_b}', 'docs', 'reports/b.pdf')"#
        ),
    )
    .await
    .unwrap();

    let router = core_lib::app_router_with(Some(registry));
    let token_a = mint(&tenant_a.to_string(), "tenant_vault_a");
    let token_b = mint(&tenant_b.to_string(), "tenant_vault_b");

    // A asks for its OWN document ⇒ success shape (Requirement 9.1/9.2).
    let before = chrono::Utc::now();
    let out = post(
        &router,
        vault_query(),
        serde_json::json!({"t": tenant_a, "d": owned_by_a}),
        &token_a,
    )
    .await;
    assert!(out["errors"].is_null(), "{out}");
    let result = &out["data"]["getPrivateDocumentUrl"];
    assert_eq!(
        result["documentId"],
        owned_by_a.to_string(),
        "document id passthrough"
    );
    let url = result["authorizedUrl"].as_str().unwrap();
    let expected_prefix = format!("{ACCOUNT_URL}/docs/reports/q1.pdf?");
    assert!(
        url.starts_with(&expected_prefix),
        "single-blob URL shape; got {url}"
    );
    assert!(!url.contains(ACCOUNT_KEY), "key must never appear in URL");
    let expires_at = result["expiresAt"].as_str().unwrap();
    assert!(
        expires_at.ends_with("+00:00"),
        "isoformat offset; got {expires_at}"
    );
    let parsed = chrono::DateTime::parse_from_rfc3339(expires_at).expect("isoformat expires_at");
    let ttl_secs = (parsed.with_timezone(&chrono::Utc) - before).num_seconds();
    assert!(
        (780..=900).contains(&ttl_secs),
        "TTL ≈ 15 min from issue; got {ttl_secs}s"
    );

    // A asks for B's document id ⇒ FORBIDDEN, no URL issued (Property 14).
    let out2 = post(
        &router,
        vault_query(),
        serde_json::json!({"t": tenant_a, "d": owned_by_b}),
        &token_a,
    )
    .await;
    assert_eq!(
        out2["errors"][0]["extensions"]["code"], "FORBIDDEN",
        "{out2}"
    );
    assert_eq!(
        out2["errors"][0]["message"],
        "Authorization failure: the requested document is not owned by this tenant"
    );
    assert!(out2["data"]["getPrivateDocumentUrl"].is_null());
    assert!(
        serde_json::to_string(&out2)
            .unwrap()
            .find(".blob.core.windows.net")
            .is_none(),
        "no URL may leak in an error response"
    );

    // B asks for A's document id ⇒ FORBIDDEN as well.
    let out3 = post(
        &router,
        vault_query(),
        serde_json::json!({"t": tenant_b, "d": owned_by_a}),
        &token_b,
    )
    .await;
    assert_eq!(
        out3["errors"][0]["extensions"]["code"], "FORBIDDEN",
        "{out3}"
    );
    assert!(out3["data"]["getPrivateDocumentUrl"].is_null());
}
