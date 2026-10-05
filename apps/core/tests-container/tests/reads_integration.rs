//! Read-path integration (tasks 4.2/4.3) — balances + ledger pages against a
//! live container, exercising routing (`search_path`) → SQL →
//! Monetary_String/isoformat rendering through the lane-aware accounting
//! services (HC11: the GraphQL/REST read fields retired; the services are
//! the surface canonical reads and the migration-fence checks share).

mod common;

use common::{create_database, settings_for, start_postgres};
use sea_orm::ConnectionTrait;
use std::sync::Arc;

/// Tenant context for the service calls — the same scope the retired
/// perimeter decoded out of the JWT.
fn ctx(tenant_id: &str, schema: &str) -> core_lib::auth::TenantContext {
    core_lib::auth::TenantContext {
        user_id: "user-reads".into(),
        tenant_id: tenant_id.into(),
        schema_name: schema.into(),
        scopes: vec!["ledger:read".into()],
    }
}

#[tokio::test]
async fn reads_render_exact_money_and_pages() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;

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

    let ctx = ctx(&tenant_a.to_string(), "tenant_reads_a");

    // --- Balances ------------------------------------------------------------
    let accounts = core_lib::accounting::list_accounts(&registry, &ctx)
        .await
        .expect("list accounts");
    assert_eq!(accounts.len(), 2);
    for a in &accounts {
        match a.account_number.as_str() {
            "1000" => assert_eq!(a.balance, "1200.5000"),
            "2000" => assert_eq!(a.balance, "-318204.1000"),
            other => panic!("unexpected account {other}"),
        }
    }

    // --- Ledger page (keyset — newest first) ---------------------------------
    let page = core_lib::accounting::ledger_page(&registry, &ctx, None, Some(1), true)
        .await
        .expect("ledger page");
    assert_eq!(page.total_count, Some(2));
    let first = &page.entries[0];
    assert_eq!(first.posted_at, "2026-01-21T09:30:10.500000+00:00");
    assert_eq!(first.credit_amount, "250.1234");
    assert_eq!(first.description, "second");
    assert_eq!(first.account_number, "2000");

    // Next page: the keyset walks to older history.
    let cursor = page.next_cursor.clone().expect("more history");
    let page2 =
        core_lib::accounting::ledger_page(&registry, &ctx, Some(&cursor), Some(10), true)
            .await
            .expect("ledger page 2");
    assert_eq!(page2.entries.len(), 1);
    assert_eq!(page2.entries[0].posted_at, "2026-01-20T12:00:00+00:00");
    assert_eq!(page2.entries[0].debit_amount, "100.0000");
    assert_eq!(page2.entries[0].description, "first");

    // The opaque cursor accepts only the shared keyset codec — a raw row id
    // is not a valid cursor and must reject as validation, never SQL.
    let page3 = core_lib::accounting::ledger_page(
        &registry,
        &ctx,
        Some(page2.entries[0].id.as_str()),
        Some(10),
        true,
    )
    .await;
    assert!(matches!(
        page3,
        Err(core_lib::accounting::AccountingError::Validation(_))
    ));

    // A cursor positioned before the oldest row yields the empty page with
    // the count intact (the offset-beyond-count case of Req 7.3).
    let exhausted = core_lib::db::cursor::encode_keyset(
        chrono::DateTime::parse_from_rfc3339("2026-01-01T00:00:00+00:00")
            .unwrap()
            .with_timezone(&chrono::Utc),
        &uuid::Uuid::nil(),
    );
    let empty = core_lib::accounting::ledger_page(
        &registry,
        &ctx,
        Some(&exhausted),
        Some(10),
        true,
    )
    .await
    .expect("empty tail page");
    assert_eq!(empty.total_count, Some(2));
    assert_eq!(empty.entries.len(), 0);

    // Malformed cursor rejects before any DB work — the keyset-era
    // equivalent of the deleted negative-offset BAD_USER_INPUT guard.
    let malformed = core_lib::accounting::ledger_page(
        &registry,
        &ctx,
        Some("!!not-a-cursor!!"),
        Some(10),
        true,
    )
    .await;
    assert!(matches!(
        malformed,
        Err(core_lib::accounting::AccountingError::Validation(_))
    ));
}

/// Deep-history account ledger (>500 rows) must page backward by keyset with
/// exact running balances, and the page walk must plan over
/// `idx_ledger_account_posted_id` — no sort, no OFFSET. (Req D1)
#[tokio::test]
async fn account_ledger_pages_over_500_rows() {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return;
    }
    let _guard = core_lib::tests_env_lock().await;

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

    let ctx = ctx(&tenant.to_string(), "tenant_ledger_a");

    // Walk all 610 rows in pages of 200 — newest window first, each page
    // chronological, opening balance exact, no OFFSET.
    let mut cursor: Option<String> = None;
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut expected_closing = 610_i64; // newest page ends at the full balance
    let mut page_no = 0;
    loop {
        let page = core_lib::accounting::account_ledger_page(
            &registry,
            &ctx,
            "1000",
            cursor.as_deref(),
            Some(200),
        )
        .await
        .expect("account ledger page");
        page_no += 1;
        if page_no <= 3 {
            assert_eq!(page.rows.len(), 200, "page {page_no} row count");
        } else {
            assert_eq!(page.rows.len(), 10, "final page row count");
        }
        // Exact opening balance = (global position of first row) - 1.
        let first_running = page.rows[0].running_balance.as_str();
        let opening_expected = format!("{}.0000", expected_closing - page.rows.len() as i64);
        assert_eq!(
            page.opening_balance.as_str(),
            opening_expected,
            "page {page_no} opening"
        );
        // Rows chronological inside the page; last running balance is exact.
        for w in page.rows.windows(2) {
            assert!(
                w[0].posted_at.as_str() <= w[1].posted_at.as_str(),
                "page {page_no} not chronological"
            );
        }
        assert_eq!(
            first_running,
            format!("{}.0000", expected_closing - page.rows.len() as i64 + 1)
        );
        assert_eq!(
            page.rows.last().unwrap().running_balance.as_str(),
            format!("{expected_closing}.0000"),
            "page {page_no} closing"
        );
        for r in &page.rows {
            assert!(seen.insert(r.id.clone()), "dup id");
        }
        expected_closing -= page.rows.len() as i64;
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => break,
        }
        assert!(page_no < 6, "cursor walk did not terminate");
    }
    assert_eq!(seen.len(), N as usize, "every ledger row reachable");

    // A max-limit page still bounds the scan.
    let capped = core_lib::accounting::account_ledger_page(
        &registry,
        &ctx,
        "1000",
        None,
        Some(99999),
    )
    .await
    .expect("clamped page");
    assert_eq!(capped.rows.len(), 500, "clamped to max");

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
