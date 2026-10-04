//! Command-path integration (task 5.x) — native commit semantics against a
//! live container: optimistic concurrency, verbatim payloads, same-transaction
//! projections, resilient degradation, append-only preservation.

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
    let token = mint(&tenant_a.to_string(), "tenant_cmds_a", &["ledger:write"]);

    // --- E2E: bookManualJournalEntry through GraphQL ------------------------
    let out = post(
        &router,
        serde_json::json!({
            "query": "mutation($t: ID!, $input: JournalEntryInput!) { \
              bookManualJournalEntry(tenantId: $t, input: $input) { \
                success aggregateVersion errorDetails } }",
            "variables": {
                "t": tenant_a,
                "input": {
                    "description": "E2E entry",
                    "valueDate": "2026-01-20",
                    "lines": [
                        {"accountNumber":"1000","debitAmount":"1200.0000","creditAmount":"0.0000"},
                        {"accountNumber":"2000","debitAmount":"0.0000","creditAmount":"1200.0000"}
                    ]
                }
            }
        }),
        &token,
    )
    .await;
    assert!(out["errors"].is_null(), "{out}");
    let status = &out["data"]["bookManualJournalEntry"];
    assert_eq!(status["success"], true, "{out}");
    assert_eq!(status["aggregateVersion"], 1);
    assert!(status["errorDetails"].is_null());

    // Event appended exactly once at version 1 with verbatim snake_case data.
    let pool_conn = registry.dedicated_tenant_pool_connection().await.unwrap();
    let ev = ConnectionTrait::query_one(
        &pool_conn,
        Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT version::text AS v, event_type, data->'lines'->0->>'debit_amount' AS d0 FROM \"tenant_cmds_a\".events"
                .to_string(),
        ),
    )
    .await
    .unwrap()
    .expect("event exists");
    assert_eq!(ev.try_get::<String>("", "v").unwrap(), "1");
    assert_eq!(
        ev.try_get::<String>("", "event_type").unwrap(),
        "BOOK_JOURNAL_ENTRY"
    );
    assert_eq!(
        ev.try_get::<String>("", "d0").unwrap(),
        "1200.0000",
        "amount must ride verbatim"
    );

    // Projections applied in-tx: balances + one entry per line.
    let bal = ConnectionTrait::query_all(
        &pool_conn,
        Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT account_number, current_balance::text AS b FROM \"tenant_cmds_a\".chart_of_accounts ORDER BY account_number"
                .to_string(),
        ),
    )
    .await
    .unwrap();
    assert_eq!(bal.len(), 2);
    assert_eq!(bal[0].try_get::<String>("", "b").unwrap(), "1200.0000");
    assert_eq!(bal[1].try_get::<String>("", "b").unwrap(), "-1200.0000");

    let entries = ConnectionTrait::query_one(
        &pool_conn,
        Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT count(*)::text AS n FROM \"tenant_cmds_a\".projected_ledger_entries"
                .to_string(),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(entries.try_get::<String>("", "n").unwrap(), "2");

    // --- Optimistic concurrency (Property 10/12): direct handler calls ------
    let agg = Uuid::new_v4();
    let cmd_ok = core_lib::ledger::CommitCommand {
        user_id: "user-cmds".into(),
        command_type: "LEDGER_SEED".into(),
        aggregate_id: agg,
        expected_version: 0,
        execution_id: None,
        raw_json_payload: "{}".into(),
        canonical_runtime: false,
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
        command_type: "LEDGER_SEED".into(),
        aggregate_id: agg,
        expected_version: 0,
        execution_id: None,
        raw_json_payload: "{}".into(),
        canonical_runtime: false,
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

    // --- Atomicity (Property 11): projection failure rolls back the append --
    let bad_agg = Uuid::new_v4();
    let cmd_bad = core_lib::ledger::CommitCommand {
        user_id: "user-cmds".into(),
        command_type: "BOOK_JOURNAL_ENTRY".into(),
        aggregate_id: bad_agg,
        expected_version: 0,
        execution_id: None,
        raw_json_payload: r#"{"description":"bad","value_date":"2026-01-20","lines":[{"account_number":"BAD","debit_amount":"NOT_A_NUMBER","credit_amount":"0"}]}"#.into(),
        canonical_runtime: false,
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
    // The numeric cast fails inside the transaction ⇒ whole unit rolls back.
    match &result {
        Err(_) => {} // transaction rolled back with the projection error
        Ok(Ok(outcome)) => assert!(!outcome.success, "bad payload must not commit"),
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
        "projection failure must roll back the event append (Req 8.5)"
    );

    // --- overrideAiReconciliation records without AI matching ---------------
    let token_approve = mint(&tenant_a.to_string(), "tenant_cmds_a", &["invoice:approve"]);
    let out = post(
        &router,
        serde_json::json!({
            "query": "mutation($t: ID!, $input: ReconciliationOverrideInput!) { \
              overrideAiReconciliation(tenantId: $t, input: $input) { success reconciledAt } }",
            "variables": {
                "t": tenant_a,
                "input": {
                    "bankTransactionId": Uuid::new_v4(),
                    "matchedSystemEntityId": Uuid::new_v4(),
                    "overrideReason": "operator confirmed match"
                }
            }
        }),
        &token_approve,
    )
    .await;
    assert!(out["errors"].is_null(), "{out}");
    let rec = &out["data"]["overrideAiReconciliation"];
    assert_eq!(rec["success"], true);
    assert!(rec["reconciledAt"].as_str().unwrap().contains("+00:00"));

    // Pools close when the Arc drops at test end; explicit disposal would
    // require unwrapping the shared handle.
}
