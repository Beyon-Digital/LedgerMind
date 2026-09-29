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
    assert_eq!(
        page2["entries"][0]["postedAt"],
        "2026-01-21T09:30:10.500000+00:00"
    );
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

async fn get(router: &axum::Router, path: &str, token: &str) -> Value {
    use tower::ServiceExt;
    let response = router
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method(axum::http::Method::GET)
                .uri(path)
                .header("authorization", format!("Bearer {token}"))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .expect("responds");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).expect("JSON")
}

/// Deep-history account ledger (>500 rows) must page backward by keyset with
/// exact running balances, and the page walk must plan over
/// `idx_ledger_account_posted_id` — no sort, no OFFSET. (Req D1)
#[tokio::test]
async fn account_ledger_pages_over_500_rows() {
    if std::env::var("SKIP_DOCKER_TESTS").is_ok() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "ledger_global_catalog").await;
    create_database(&base_url, "ledger_tenant_pool").await;

    let settings = settings_for(&host, port, "ledger_global_catalog", "ledger_tenant_pool");
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    let bootstrap = core_lib::db::bootstrap(&registry).await.expect("bootstrap");
    assert!(bootstrap.success);

    let tenant = uuid::Uuid::new_v4();
    ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant}', 'Ledger Tenant', 'STARTUP_POOL', 'tenant_ledger_a')"
        ),
    )
    .await
    .unwrap();
    let dedicated = registry.dedicated_tenant_pool_connection().await.unwrap();
    let provisioned =
        core_lib::db::provision_startup_pool_tenant(&registry, tenant, "tenant_ledger_a")
            .await
            .unwrap();
    assert!(provisioned.success);

    ConnectionTrait::execute_unprepared(
        &dedicated,
        r#"INSERT INTO "tenant_ledger_a".chart_of_accounts
             (account_number, account_name, account_type, current_balance)
           VALUES ('1000', 'Cash', 'ASSET', 610.0000),
                  ('2000', 'Revenue', 'REVENUE', -2000.0000)"#,
    )
    .await
    .unwrap();

    // 610 entries, debit 1.0000 each (running balance == global position).
    // posted_at ties in groups of 3 so the (posted_at, id) tiebreak is real.
    // Account '2000' carries 2000 more rows so `account_id =` is selective —
    // without it the planner prefers idx_ledger_posted_id + filter (fine in a
    // one-account sandbox, wrong at production shape).
    const N: i64 = 610;
    ConnectionTrait::execute_unprepared(
        &dedicated,
        r#"INSERT INTO "tenant_ledger_a".projected_ledger_entries
             (source_event_id, journal_entry_id, account_id, debit_amount, credit_amount, description, posted_at)
           SELECT uuid_generate_v4(), uuid_generate_v4(), c.id,
                  1.0000, 0.0000, 'entry-' || g.i,
                  TIMESTAMPTZ '2026-01-01 00:00:00+00' + (g.i / 3) * INTERVAL '1 second'
           FROM generate_series(1, 610) AS g(i)
           JOIN "tenant_ledger_a".chart_of_accounts c ON c.account_number = '1000'"#,
    )
    .await
    .unwrap();
    ConnectionTrait::execute_unprepared(
        &dedicated,
        r#"INSERT INTO "tenant_ledger_a".projected_ledger_entries
             (source_event_id, journal_entry_id, account_id, debit_amount, credit_amount, description, posted_at)
           SELECT uuid_generate_v4(), uuid_generate_v4(), c.id,
                  0.0000, 1.0000, 'rev-' || g.i,
                  TIMESTAMPTZ '2025-06-01 00:00:00+00' + g.i * INTERVAL '1 minute'
           FROM generate_series(1, 2000) AS g(i)
           JOIN "tenant_ledger_a".chart_of_accounts c ON c.account_number = '2000'"#,
    )
    .await
    .unwrap();

    let router = core_lib::app_router_with(Some(registry));
    let token = mint(&tenant.to_string(), "tenant_ledger_a");

    // Walk all 610 rows in pages of 200 — newest window first, each page
    // chronological, opening balance exact, no OFFSET.
    let mut cursor: Option<String> = None;
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut expected_closing = 610_i64; // newest page ends at the full balance
    let mut page_no = 0;
    loop {
        let mut path = "/api/v1/ledger/1000/page?limit=200".to_string();
        if let Some(c) = &cursor {
            path.push_str(&format!("&cursor={c}"));
        }
        let page = get(&router, &path, &token).await;
        let rows = page["rows"].as_array().unwrap();
        page_no += 1;
        if page_no <= 3 {
            assert_eq!(rows.len(), 200, "page {page_no} row count");
        } else {
            assert_eq!(rows.len(), 10, "final page row count");
        }
        // Exact opening balance = (global position of first row) - 1.
        let first_running = rows[0]["running_balance"].as_str().unwrap();
        let opening_expected = format!("{}.0000", expected_closing - rows.len() as i64);
        assert_eq!(
            page["opening_balance"].as_str().unwrap(),
            opening_expected,
            "page {page_no} opening"
        );
        // Rows chronological inside the page; last running balance is exact.
        for w in rows.windows(2) {
            assert!(
                w[0]["posted_at"].as_str().unwrap() <= w[1]["posted_at"].as_str().unwrap(),
                "page {page_no} not chronological"
            );
        }
        assert_eq!(
            first_running,
            format!("{}.0000", expected_closing - rows.len() as i64 + 1)
        );
        assert_eq!(
            rows.last().unwrap()["running_balance"].as_str().unwrap(),
            format!("{expected_closing}.0000"),
            "page {page_no} closing"
        );
        for r in rows {
            assert!(seen.insert(r["id"].as_str().unwrap().to_string()), "dup id");
        }
        expected_closing -= rows.len() as i64;
        match page["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_string()),
            None => break,
        }
        assert!(page_no < 6, "cursor walk did not terminate");
    }
    assert_eq!(seen.len(), N as usize, "every ledger row reachable");

    // A max-limit page still bounds the scan.
    let capped = get(&router, "/api/v1/ledger/1000/page?limit=99999", &token).await;
    assert_eq!(
        capped["rows"].as_array().unwrap().len(),
        500,
        "clamped to max"
    );

    // EXPLAIN evidence — the page walk must be a bounded index range scan on
    // idx_ledger_account_posted_id, never a sort over the account's history.
    // ANALYZE first so the planner sees the real cardinality; without stats
    // it under-estimates and bitmap+sorts (what this index prevents at scale).
    ConnectionTrait::execute_unprepared(
        &dedicated,
        r#"ANALYZE "tenant_ledger_a".projected_ledger_entries"#,
    )
    .await
    .unwrap();
    // First page — bounded backward index scan, no sort.
    let first = explain_plan(
        &dedicated,
        "EXPLAIN SELECT e.id FROM \"tenant_ledger_a\".projected_ledger_entries e \
         WHERE e.account_id = (SELECT id FROM \"tenant_ledger_a\".chart_of_accounts \
         WHERE account_number = '1000') ORDER BY e.posted_at DESC, e.id DESC LIMIT 200",
    )
    .await;
    eprintln!("--- EXPLAIN first page ---\n{first}\n---");
    assert!(first.contains("idx_ledger_account_posted_id"), "{first}");
    assert!(!first.contains("Sort"), "{first}");
    // Cursor page — the keyset predicate must ride the same index.
    let cursor_page = explain_plan(
        &dedicated,
        "EXPLAIN SELECT e.id FROM \"tenant_ledger_a\".projected_ledger_entries e \
         WHERE e.account_id = (SELECT id FROM \"tenant_ledger_a\".chart_of_accounts \
         WHERE account_number = '1000') \
         AND (e.posted_at, e.id) < (TIMESTAMPTZ '2026-01-01 00:01:00+00', \
         '00000000-0000-0000-0000-000000000001'::uuid) \
         ORDER BY e.posted_at DESC, e.id DESC LIMIT 200",
    )
    .await;
    eprintln!("--- EXPLAIN cursor page ---\n{cursor_page}\n---");
    assert!(
        cursor_page.contains("idx_ledger_account_posted_id"),
        "{cursor_page}"
    );
    assert!(!cursor_page.contains("Sort"), "{cursor_page}");
    // Opening-balance aggregate — the account+keyset predicate must be pushed
    // into the scan (the scan TYPE is the planner's call: at this fixture's
    // cardinality a seq scan wins; at production depth the composite index
    // serves the same predicate as a bounded range scan).
    let opening = explain_plan(
        &dedicated,
        "EXPLAIN SELECT COALESCE(SUM(debit_amount - credit_amount), 0) \
         FROM \"tenant_ledger_a\".projected_ledger_entries \
         WHERE account_id = (SELECT id FROM \"tenant_ledger_a\".chart_of_accounts \
         WHERE account_number = '1000') \
         AND (posted_at, id) < (TIMESTAMPTZ '2026-01-01 00:01:00+00', \
         '00000000-0000-0000-0000-000000000001'::uuid)",
    )
    .await;
    eprintln!("--- EXPLAIN opening balance ---\n{opening}\n---");
    assert!(opening.contains("account_id = $0"), "{opening}");
}

async fn explain_plan(conn: &sea_orm::DatabaseConnection, sql: &str) -> String {
    conn.query_all(sea_orm::Statement::from_string(
        sea_orm::DbBackend::Postgres,
        sql.to_string(),
    ))
    .await
    .unwrap()
    .iter()
    .map(|r| r.try_get::<String>("", "QUERY PLAN").unwrap_or_default())
    .collect::<Vec<_>>()
    .join("\n")
}
