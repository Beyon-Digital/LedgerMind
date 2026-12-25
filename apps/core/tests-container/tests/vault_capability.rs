//! Task 26 (requirement 5.4): the capability report tells a missing vault key
//! apart from an invalid one.
//!
//! This binary holds exactly ONE test function because it mutates the process
//! environment (`FINANCE_SECRETS_KEY`); the other test binaries run tests
//! concurrently and must not share it.

mod common;
mod finance_harness;

use std::sync::Arc;

use axum::http::Request;
use finance_harness::fixtures::FinanceHarness;
use http_body_util::BodyExt;
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;

const SECRET: &str = "vault-capability-secret";
const KEY_ENV: &str = "FINANCE_SECRETS_KEY";
const STORE: &str = "commercial.bank_detail.store";

fn mint(user: Uuid, tenant_id: Uuid, schema: &str) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({
            "sub": user.to_string(),
            "exp": chrono::Utc::now().timestamp() + 86_400,
            "active_tenant_context": tenant_id.to_string(),
            "tenant_mappings": [{
                "tenant_id": tenant_id.to_string(),
                "schema_name": schema,
                "scopes": OWNER_SCOPES,
            }],
        }),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

async fn capabilities(router: &axum::Router, token: &str, entity: Uuid) -> Value {
    let req = Request::builder()
        .method("GET")
        .uri("/api/v2/finance/capabilities")
        .header("authorization", format!("Bearer {token}"))
        .header("x-entity-id", entity.to_string())
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router.clone().oneshot(req).await.expect("responds");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).expect("json");
    body.get("data").cloned().unwrap_or(body)
}

/// (operation row's available, its reason, inventory row's reason).
fn store_state(caps: &Value) -> (bool, Value, Value) {
    let row = caps["operations"]
        .as_array()
        .expect("operations")
        .iter()
        .find(|o| o["operation"] == STORE)
        .expect("the store operation is reported");
    let inv = caps["inventory"]
        .as_array()
        .expect("inventory")
        .iter()
        .find(|o| o["operation"] == STORE)
        .expect("the store operation is in the inventory");
    (
        row["available"].as_bool().unwrap(),
        row["unavailable_reason"].clone(),
        inv["unavailable_reason"].clone(),
    )
}

#[tokio::test]
async fn the_capability_report_separates_a_missing_key_from_an_invalid_one() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    let Some(harness) = FinanceHarness::boot("vault-cap").await else {
        return;
    };
    let tenant = harness.pool_tenant("vault-cap").await;
    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("catalog ddl");
    harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('USD','US',1,'service')",
            tenant.table("workspace_preferences")
        ))
        .await
        .expect("workspace preferences");
    let owner = Uuid::new_v4();
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{owner}','{owner}@vaultcap.test','!external-auth','','') ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
    let scopes = format!(
        "ARRAY[{}]::text[]",
        OWNER_SCOPES
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    );
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{owner}','{}','COMPANY_OWNER',{scopes})",
            tenant.tenant_id
        ))
        .await
        .unwrap();
    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");
    let ht = harness.begin_tx(&tenant).await;
    context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    for ddl in [
        core_lib::finance::commands::ddl::TENANT_DDL,
        core_lib::finance::evidence::ddl::TENANT_DDL,
        core_lib::finance::posting::ddl::TENANT_DDL,
        core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("ddl applies");
    }
    ht.commit().await.expect("ddl commit");
    let router = axum::Router::new()
        .merge(core_lib::api::v2::v2_router())
        .with_state(core_lib::AppState {
            schema: Arc::new(core_lib::graphql::build_schema()),
            registry: Some(harness.registry.clone()),
            auth_verifier: None,
            media_backend: None,
            runner: None,
            local: None,
        });
    let token = mint(owner, tenant.tenant_id, &tenant.schema);

    // No key: unavailable, "not configured", in the row and the inventory.
    std::env::remove_var(KEY_ENV);
    let (available, reason, inv) =
        store_state(&capabilities(&router, &token, mapped.entity_id).await);
    assert!(!available);
    assert_eq!(reason, json!("vault_not_configured"));
    assert_eq!(inv, json!("vault_not_configured"));

    // A key that is not 32 bytes of base64: unavailable, "invalid".
    std::env::set_var(KEY_ENV, "definitely-not-a-key");
    let (available, reason, inv) =
        store_state(&capabilities(&router, &token, mapped.entity_id).await);
    assert!(!available);
    assert_eq!(reason, json!("vault_key_invalid"));
    assert_eq!(inv, json!("vault_key_invalid"));

    // A valid 32-byte key: available, no reason.
    std::env::set_var(KEY_ENV, "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk=");
    let caps = capabilities(&router, &token, mapped.entity_id).await;
    let (available, reason, inv) = store_state(&caps);
    assert!(available, "{reason}");
    assert_eq!(reason, Value::Null);
    assert_eq!(inv, Value::Null);

    // Only the operations that open or seal bank details depend on the key.
    std::env::remove_var(KEY_ENV);
    let caps = capabilities(&router, &token, mapped.entity_id).await;
    let other = caps["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| {
            let operation = o["operation"].as_str().unwrap();
            !core_lib::finance::vault::needs_key(operation)
                && o["unavailable_reason"] == json!("vault_not_configured")
        })
        .count();
    assert_eq!(other, 0, "the vault reason leaked onto another operation");
}
