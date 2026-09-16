//! Read-path integration (tasks 4.2/4.3) — balances + ledger page against a
//! live container, exercising the full stack: JWT → guards → routing
//! (`search_path`) → SQL → Monetary_String/isoformat rendering.

mod common;

use common::{create_database, settings_for, start_postgres};
use http_body_util::BodyExt;
use sea_orm::ConnectionTrait;
use serde_json::Value;
use std::sync::Arc;

const SECRET: &str = "reads-integration-secret";

fn mint(tenant_id: &str, schema: &str) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &serde_json::json!({
            "sub": "user-reads",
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

#[tokio::test]
async fn reads_render_exact_money_and_pages() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "reads_global_catalog").await;
    create_database(&base_url, "reads_tenant_pool").await;

    let settings = settings_for(&host, port, "reads_global_catalog", "reads_tenant_pool");
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    let bootstrap = core_lib::db::bootstrap(&registry).await.expect("bootstrap");
    assert!(bootstrap.success);

    // Provision tenant A and seed its projections.
    let tenant_a = uuid::Uuid::new_v4();
    ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant_a}', 'Reads Tenant', 'STARTUP_POOL', 'tenant_reads_a')"
        ),
    )
    .await
    .unwrap();
    let dedicated = registry.dedicated_tenant_pool_connection().await.unwrap();
    let provisioned =
        core_lib::db::provision_startup_pool_tenant(&registry, tenant_a, "tenant_reads_a")
            .await
            .unwrap();
    assert!(provisioned.success);

    ConnectionTrait::execute_unprepared(
        &dedicated,
        r#"INSERT INTO "tenant_reads_a".chart_of_accounts
             (account_number, account_name, account_type, current_balance)
           VALUES ('1000', 'Cash', 'ASSET', 1200.5000),
                  ('2000', 'Revenue', 'REVENUE', -318204.1000)"#,
    )
    .await
    .unwrap();

    // Two entries with distinct posted_at to pin ORDER BY (posted_at, id).
    ConnectionTrait::execute_unprepared(
        &dedicated,
        r#"INSERT INTO "tenant_reads_a".projected_ledger_entries
             (source_event_id, journal_entry_id, account_id, debit_amount, credit_amount, description, posted_at)
           SELECT uuid_generate_v4(), uuid_generate_v4(), c.id,
                  v.debit, v.credit, v.description, v.posted_at
           FROM (VALUES
             ('1000', 100.0000, 0.0000, 'first', TIMESTAMPTZ '2026-01-20 12:00:00+00'),
             ('2000', 0.0000, 250.1234, 'second', TIMESTAMPTZ '2026-01-21 09:30:10.5+00')
           ) AS v(account_number, debit, credit, description, posted_at)
           JOIN "tenant_reads_a".chart_of_accounts c ON c.account_number = v.account_number"#,
    )
    .await
    .unwrap();

    let router = core_lib::app_router_with(Some(registry));
    let token = mint(&tenant_a.to_string(), "tenant_reads_a");

    // --- Balances ------------------------------------------------------------
    let out = post(
        &router,
        "query($t: ID!) { getAccountBalances(tenantId: $t) { accountNumber balance } }",
        serde_json::json!({"t": tenant_a}),
        &token,
    )
    .await;
    assert!(out["errors"].is_null(), "{out}");
    let rows = out["data"]["getAccountBalances"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows {
        match row["accountNumber"].as_str().unwrap() {
            "1000" => assert_eq!(row["balance"], "1200.5000"),
            "2000" => assert_eq!(row["balance"], "-318204.1000"),
            other => panic!("unexpected account {other}"),
        }
    }

    // --- Ledger page ---------------------------------------------------------
    let out = post(
        &router,
        "query($t: ID!, $limit: Int!, $offset: Int!) { \
           getTransactionLedger(tenantId: $t, limit: $limit, offset: $offset) { \
             totalCount entries { postedAt debits credits description } } }",
        serde_json::json!({"t": tenant_a, "limit": 1, "offset": 0}),
        &token,
    )
    .await;
    assert!(out["errors"].is_null(), "{out}");
    let page = &out["data"]["getTransactionLedger"];
    assert_eq!(page["totalCount"], 2);
    let first = &page["entries"][0];
    assert_eq!(first["postedAt"], "2026-01-20T12:00:00+00:00");
    assert_eq!(first["debits"], "100.0000");
    assert_eq!(first["credits"], "0.0000");
    assert_eq!(first["description"], "first");

    // Second page: stable ordering continues.
    let out2 = post(
        &router,
        "query($t: ID!) { getTransactionLedger(tenantId: $t, limit: 10, offset: 1) { totalCount entries { postedAt credits } } }",
        serde_json::json!({"t": tenant_a}),
        &token,
    )
    .await;
    let page2 = &out2["data"]["getTransactionLedger"];
    assert_eq!(page2["entries"][0]["postedAt"], "2026-01-21T09:30:10.500000+00:00");
    assert_eq!(page2["entries"][0]["credits"], "250.1234");

    // Offset beyond count ⇒ empty page, accurate count (Req 7.3).
    let out3 = post(
        &router,
        "query($t: ID!) { getTransactionLedger(tenantId: $t, limit: 10, offset: 99) { totalCount entries { id } } }",
        serde_json::json!({"t": tenant_a}),
        &token,
    )
    .await;
    let page3 = &out3["data"]["getTransactionLedger"];
    assert_eq!(page3["totalCount"], 2);
    assert_eq!(page3["entries"].as_array().unwrap().len(), 0);

    // Negative offset still rejected BEFORE any DB work (BAD_USER_INPUT).
    let out4 = post(
        &router,
        "query($t: ID!) { getTransactionLedger(tenantId: $t, limit: 10, offset: -1) { totalCount entries { id } } }",
        serde_json::json!({"t": tenant_a}),
        &token,
    )
    .await;
    assert_eq!(out4["errors"][0]["extensions"]["code"], "BAD_USER_INPUT");
}
