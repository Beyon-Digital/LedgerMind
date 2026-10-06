//! Performance benchmarks (brief §Wave 6): measured statement counts and
//! wall times for the paged read paths at ledger depth. The contract being
//! proven is not a fixed latency (container timings vary) but the shape of
//! the work: statements per page must be CONSTANT regardless of cursor depth
//! (keyset, never OFFSET — an O(depth) regression would surface as a
//! statement-count or wall-time blow-up), and every page must issue the same
//! small bounded statement set. Timings are printed for the report; the hard
//! assertions are the statement counts.
//!
//! Validates: §R perf benchmarks, §X.1 (deep history stays reachable).

mod common;

use common::{create_database, settings_for, start_postgres};
use core_lib::accounting::{self, AccountSpec};
use core_lib::auth::TenantContext;
use sea_orm::ConnectionTrait;
use std::sync::Arc;

const SECRET: &str = "ledger-test-secret";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paged_reads_flat_statements_at_depth() {
    if common::docker_tests_disabled() {
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "bench_global_catalog").await;
    create_database(&base_url, "bench_tenant_pool").await;
    let settings = settings_for(&host, port, "bench_global_catalog", "bench_tenant_pool");
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    assert!(
        core_lib::db::bootstrap(&registry)
            .await
            .expect("bootstrap")
            .success
    );
    let tenant = uuid::Uuid::new_v4();
    ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant}', 'Bench Tenant', 'STARTUP_POOL', 'tenant_bench')"
        ),
    )
    .await
    .unwrap();
    assert!(
        core_lib::db::provision_startup_pool_tenant(&registry, tenant, "tenant_bench")
            .await
            .unwrap()
            .success
    );

    let ctx = TenantContext {
        user_id: "11111111-1111-1111-1111-111111111111".to_string(),
        tenant_id: tenant.to_string(),
        schema_name: "tenant_bench".to_string(),
        scopes: vec!["ledger:read".to_string()],
    };

    // Seed: two accounts; '1000' gets 5000 ledger rows, '2000' gets 2000 so
    // the account predicate is meaningfully selective.
    for spec in [
        AccountSpec {
            account_number: "1000".to_string(),
            account_name: "Cash".to_string(),
            account_type: "ASSET".to_string(),
            is_active: None,
        },
        AccountSpec {
            account_number: "2000".to_string(),
            account_name: "Revenue".to_string(),
            account_type: "REVENUE".to_string(),
            is_active: None,
        },
    ] {
        accounting::insert_chart_account_scoped(&registry, &ctx, &spec)
            .await
            .unwrap();
    }
    let dedicated = registry.dedicated_tenant_pool_connection().await.unwrap();
    ConnectionTrait::execute_unprepared(
        &dedicated,
        r#"INSERT INTO "tenant_bench".projected_ledger_entries
             (source_event_id, journal_entry_id, account_id, debit_amount, credit_amount, description, posted_at)
           SELECT uuid_generate_v4(), uuid_generate_v4(), c.id,
                  1.0000, 0.0000, 'entry-' || g.i,
                  TIMESTAMPTZ '2026-01-01 00:00:00+00' + g.i * INTERVAL '1 second'
           FROM generate_series(1, 5000) AS g(i)
           JOIN "tenant_bench".chart_of_accounts c ON c.account_number = '1000'"#,
    )
    .await
    .unwrap();
    ConnectionTrait::execute_unprepared(
        &dedicated,
        r#"INSERT INTO "tenant_bench".projected_ledger_entries
             (source_event_id, journal_entry_id, account_id, debit_amount, credit_amount, description, posted_at)
           SELECT uuid_generate_v4(), uuid_generate_v4(), c.id,
                  0.0000, 1.0000, 'rev-' || g.i,
                  TIMESTAMPTZ '2025-06-01 00:00:00+00' + g.i * INTERVAL '1 minute'
           FROM generate_series(1, 2000) AS g(i)
           JOIN "tenant_bench".chart_of_accounts c ON c.account_number = '2000'"#,
    )
    .await
    .unwrap();
    ConnectionTrait::execute_unprepared(
        &dedicated,
        r#"ANALYZE "tenant_bench".projected_ledger_entries"#,
    )
    .await
    .unwrap();

    eprintln!("\n=== perf bench: 5000 rows '1000' + 2000 '2000' ===");

    // ── account_ledger_page: first vs 20-page-deep cursor ──────────────
    let mut cursor: Option<String> = None;
    let mut first_stats = None;
    let mut deep_stats = None;
    for page_no in 1..=20 {
        let (stats, page) = core_lib::db::observe::track(accounting::account_ledger_page(
            &registry,
            &ctx,
            "1000",
            cursor.as_deref(),
            Some(250),
        ))
        .await;
        let page = page.expect("page read");
        eprintln!(
            "  account_ledger_page p{page_no}: {} stmts, {} db_ms, {} rows",
            stats.statements,
            stats.db_millis(),
            page.rows.len()
        );
        if page_no == 1 {
            first_stats = Some(stats);
        }
        if page_no == 20 {
            deep_stats = Some(stats);
        }
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => break,
        }
    }
    let first = first_stats.unwrap();
    let deep = deep_stats.expect("20 pages");
    assert_eq!(
        first.statements, deep.statements,
        "statement count grew with depth — O(depth) regression"
    );
    assert!(
        first.statements <= 6,
        "unbounded statement count on a single page: {}",
        first.statements
    );
    // Bounded WORK at depth: the page's opening-balance aggregate can scan
    // more history as depth grows (by design — exactness requires it), so
    // statement counts alone don't prove flat work. A pathological
    // per-row-fetch or unindexed scan regression blows past this bound even
    // at 5k rows; the precise plan shape is asserted separately by the
    // EXPLAIN checks in reads_integration.rs.
    assert!(
        deep.db_millis() <= first.db_millis().max(25) * 10 + 250,
        "deep-page work exploded: first {} db_ms, depth-20 {} db_ms",
        first.db_millis(),
        deep.db_millis()
    );
    eprintln!(
        "  account_ledger_page: depth-20 page uses SAME {} stmts (first {} db_ms, deep {} db_ms)",
        first.statements,
        first.db_millis(),
        deep.db_millis()
    );

    // ── ledger_page (tenant-wide): first vs deep ───────────────────────
    let mut cursor: Option<String> = None;
    let mut tenant_stats = Vec::new();
    for _ in 0..8 {
        let (stats, page) = core_lib::db::observe::track(accounting::ledger_page(
            &registry,
            &ctx,
            cursor.as_deref(),
            Some(500),
            false,
        ))
        .await;
        let page = page.expect("tenant page");
        tenant_stats.push(stats);
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => break,
        }
    }
    let counts: Vec<u64> = tenant_stats.iter().map(|s| s.statements).collect();
    eprintln!("  ledger_page stmt counts over 8 pages: {counts:?}");
    assert!(
        counts.iter().all(|c| *c == counts[0]),
        "tenant ledger statement count drifted: {counts:?}"
    );
    assert!(counts[0] <= 6, "unbounded tenant page: {}", counts[0]);

    // ── overview aggregate: bounded statements at this depth ───────────
    let (ov_stats, _ov) = core_lib::db::observe::track(accounting::overview(&registry, &ctx)).await;
    eprintln!(
        "  overview @7000 rows: {} stmts, {} db_ms",
        ov_stats.statements,
        ov_stats.db_millis()
    );
    assert!(
        ov_stats.statements <= 8,
        "overview fan-out regressed: {} statements",
        ov_stats.statements
    );
}
