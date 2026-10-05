//! Command-path integration (task 5.x) — native commit semantics against a
//! live container: optimistic concurrency, verbatim payloads, append-only
//! commit (HC11 — no projector inside the transaction), resilient
//! degradation, append-only preservation.

mod common;

use common::{create_database, settings_for, start_postgres};
use sea_orm::{ConnectionTrait, Statement};
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;

const SECRET: &str = "commands-integration-secret";

fn mint(tenant_id: &str, schema: &str, scopes: &[&str]) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &serde_json::json!({
            "sub": "user-cmds",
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

async fn post(router: &axum::Router, body: Value, token: &str) -> Value {
    use tower::ServiceExt;
    let response = router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method(axum::http::Method::POST)
                .uri("/graphql")
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .expect("responds");
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    serde_json::from_slice(&bytes).expect("JSON")
}

#[tokio::test]
async fn native_commit_end_to_end() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "cmd_global_catalog").await;
    create_database(&base_url, "cmd_tenant_pool").await;

    let settings = settings_for(&host, port, "cmd_global_catalog", "cmd_tenant_pool");
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    let boot = core_lib::db::bootstrap(&registry).await.unwrap();
    assert!(boot.success);

    let tenant_a = Uuid::new_v4();
    ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant_a}', 'Cmd Tenant', 'STARTUP_POOL', 'tenant_cmds_a')"
        ),
    )
    .await
    .unwrap();
    let provisioned =
        core_lib::db::provision_startup_pool_tenant(&registry, tenant_a, "tenant_cmds_a")
            .await
            .unwrap();
    assert!(provisioned.success);

    let router = core_lib::app_router_with(Some(registry.clone()));

    // --- E2E: overrideAiReconciliation through GraphQL ----------------------
    // The only copilot-era mutation that still commits through `ledger::commit`
    // — a marker event, verbatim payload, canonical provenance tag.
    let token_approve = mint(&tenant_a.to_string(), "tenant_cmds_a", &["invoice:approve"]);
    let bank_tx = Uuid::new_v4();
    let matched = Uuid::new_v4();
    let out = post(
        &router,
        serde_json::json!({
            "query": "mutation($t: ID!, $input: ReconciliationOverrideInput!) { \
              overrideAiReconciliation(tenantId: $t, input: $input) { success reconciledAt } }",
            "variables": {
                "t": tenant_a,
                "input": {
                    "bankTransactionId": bank_tx,
                    "matchedSystemEntityId": matched,
                    "overrideReason": "operator confirmed match"
                }
            }
        }),
        &token_approve,
    )
    .await;
    assert!(out["errors"].is_null(), "{out}");
    let rec = &out["data"]["overrideAiReconciliation"];
    assert_eq!(rec["success"], true, "{out}");
    assert!(rec["reconciledAt"].as_str().unwrap().contains("+00:00"));

    // Event appended exactly once at version 1 with the verbatim payload and
    // the canonical provenance tag (the retired fence requires it).
    let pool_conn = registry.dedicated_tenant_pool_connection().await.unwrap();
    let ev = ConnectionTrait::query_one(
        &pool_conn,
        Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT version::text AS v, event_type, \
                    data->>'bank_transaction_id' AS btx, \
                    data->>'override_reason' AS reason, \
                    metadata->>'runtime' AS rt \
             FROM \"tenant_cmds_a\".events"
                .to_string(),
        ),
    )
    .await
    .unwrap()
    .expect("event exists");
    assert_eq!(ev.try_get::<String>("", "v").unwrap(), "1");
    assert_eq!(
        ev.try_get::<String>("", "event_type").unwrap(),
        "RECONCILIATION_OVERRIDE"
    );
    assert_eq!(
        ev.try_get::<String>("", "btx").unwrap(),
        bank_tx.to_string(),
        "payload must ride verbatim"
    );
    assert_eq!(
        ev.try_get::<String>("", "reason").unwrap(),
        "operator confirmed match"
    );
    assert_eq!(ev.try_get::<String>("", "rt").unwrap(), "canonical");

    // HC11/RM-04/RM-05: the legacy projection surface stays empty — no
    // projected rows, no auto-seeded chart accounts, no balance cache.
    for (table, label) in [
        ("projected_ledger_entries", "frozen projection"),
        ("chart_of_accounts", "no auto chart upsert"),
        ("tax_postings", "frozen tax table"),
    ] {
        let n = ConnectionTrait::query_one(
            &pool_conn,
            Statement::from_string(
                sea_orm::DatabaseBackend::Postgres,
                format!("SELECT count(*)::text AS n FROM \"tenant_cmds_a\".{table}"),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            n.try_get::<String>("", "n").unwrap(),
            "0",
            "{label}: {table} must stay empty"
        );
    }

    // --- Optimistic concurrency (Property 10/12): direct handler calls ------
    let agg = Uuid::new_v4();
    let cmd_ok = core_lib::ledger::CommitCommand {
        user_id: "user-cmds".into(),
        command_type: "RECONCILIATION_OVERRIDE".into(),
        aggregate_id: agg,
        expected_version: 0,
        execution_id: None,
        raw_json_payload: "{}".into(),
    };
    let target = core_lib::db::routing::resolve_target(
        &registry,
        &core_lib::auth::TenantContext {
            user_id: "user-cmds".into(),
            tenant_id: tenant_a.to_string(),
            schema_name: "tenant_cmds_a".into(),
            scopes: vec![],
        },
    )
    .await
    .unwrap();

    let outcome = core_lib::db::with_tenant_connection(&registry, target.clone(), |tx| {
        Box::pin(async move {
            core_lib::ledger::commit(tx, cmd_ok)
                .await
                .map_err(core_lib::errors::PersistenceError::from)
        })
    })
    .await
    .unwrap();
    assert!(outcome.success);
    assert_eq!(outcome.dynamic_version, 1);

    // Stale expected_version ⇒ conflict, version unmoved (stored head is 1).
    let cmd_conflict = core_lib::ledger::CommitCommand {
        user_id: "user-cmds".into(),
        command_type: "RECONCILIATION_OVERRIDE".into(),
        aggregate_id: agg,
        expected_version: 0,
        execution_id: None,
        raw_json_payload: "{}".into(),
    };
    let outcome2 = core_lib::db::with_tenant_connection(&registry, target.clone(), |tx| {
        Box::pin(async move {
            core_lib::ledger::commit(tx, cmd_conflict)
                .await
                .map_err(core_lib::errors::PersistenceError::from)
        })
    })
    .await
    .unwrap();
    assert!(!outcome2.success);
    assert!(outcome2.tracking_error.contains("version conflict"));
    assert_eq!(outcome2.dynamic_version, 0);

    // --- Atomicity (Property 11, append-only semantics): a malformed payload
    // fails the jsonb INSERT inside the transaction ⇒ whole unit rolls back.
    // Any well-formed payload commits verbatim — decode moved to the
    // migration tool.
    let bad_agg = Uuid::new_v4();
    let cmd_bad = core_lib::ledger::CommitCommand {
        user_id: "user-cmds".into(),
        command_type: "RECONCILIATION_OVERRIDE".into(),
        aggregate_id: bad_agg,
        expected_version: 0,
        execution_id: None,
        raw_json_payload: "not json".into(),
    };
    let result = core_lib::db::with_tenant_connection(&registry, target, |tx| {
        Box::pin(async move {
            Ok::<_, core_lib::errors::PersistenceError>(
                core_lib::ledger::commit(tx, cmd_bad)
                    .await
                    .map_err(core_lib::errors::PersistenceError::from),
            )
        })
    })
    .await;
    // The jsonb cast fails inside the transaction ⇒ whole unit rolls back.
    match &result {
        Err(_) => {} // transaction rolled back with the append error
        Ok(Ok(outcome)) => assert!(!outcome.success, "malformed payload must not commit"),
        Ok(Err(_)) => {} // commit surfaced the storage error
    }

    let rolled_back = ConnectionTrait::query_one(
        &pool_conn,
        Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            format!("SELECT count(*)::text AS n FROM \"tenant_cmds_a\".events WHERE aggregate_id = '{bad_agg}'"),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        rolled_back.try_get::<String>("", "n").unwrap(),
        "0",
        "append failure must roll back the unit (Req 8.5)"
    );

    // Pools close when the Arc drops at test end; explicit disposal would
    // require unwrapping the shared handle.
}
