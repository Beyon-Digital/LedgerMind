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
use sea_orm::{ConnectionTrait, TransactionTrait};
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

/// One tenant of a bench database, provisioned the way the test above does.
async fn bench_tenant(
    schema: &str,
) -> (
    testcontainers::ContainerAsync<testcontainers_modules::postgres::Postgres>,
    Arc<core_lib::db::DbRegistry>,
) {
    let (container, base_url, host, port_raw) = start_postgres().await;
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
             VALUES ('{tenant}', 'Bench Tenant', 'STARTUP_POOL', '{schema}')"
        ),
    )
    .await
    .unwrap();
    assert!(
        core_lib::db::provision_startup_pool_tenant(&registry, tenant, schema)
            .await
            .unwrap()
            .success
    );
    (container, registry)
}

const BENCH_ENTITY: &str = "00000000-0000-4000-8000-0000000000e1";
const BENCH_WAREHOUSES: [&str; 2] = [
    "00000000-0000-4000-8000-0000000000a1",
    "00000000-0000-4000-8000-0000000000a2",
];

/// Seed the reference rows the turnaround reads join (a costing policy, two
/// warehouses with a location each, the accounts, a vendor and a customer).
async fn seed_turnaround_reference(dedicated: &sea_orm::DatabaseConnection, schema: &str) {
    ConnectionTrait::execute_unprepared(
        dedicated,
        &format!(
            r#"BEGIN;
SET LOCAL search_path TO "{schema}", public;
SET LOCAL session_replication_role = replica;
INSERT INTO chart_of_accounts (account_number, account_name, account_type)
  VALUES ('1300', 'Inventory', 'ASSET'), ('5100', 'Cost of goods sold', 'EXPENSE'),
         ('5999', 'Stock adjustments', 'EXPENSE');
INSERT INTO inv_costing_policies (policy_id, entity_id, book_id, method, version, effective_from,
  created_command_id)
  VALUES ('00000000-0000-4000-8000-0000000000b1', '{BENCH_ENTITY}',
          '00000000-0000-4000-8000-0000000000b2', 'WEIGHTED_AVERAGE', 1, DATE '2026-01-01',
          '00000000-0000-4000-8000-0000000000c1');
INSERT INTO inv_warehouses (warehouse_id, entity_id, code, name, created_command_id)
  VALUES ('{w1}', '{BENCH_ENTITY}', 'W1', 'Warehouse one', '00000000-0000-4000-8000-0000000000c1'),
         ('{w2}', '{BENCH_ENTITY}', 'W2', 'Warehouse two', '00000000-0000-4000-8000-0000000000c1');
INSERT INTO inv_locations (location_id, entity_id, warehouse_id, code, is_default, created_command_id)
  VALUES ('00000000-0000-4000-8000-0000000000d1', '{BENCH_ENTITY}', '{w1}', 'MAIN', true,
          '00000000-0000-4000-8000-0000000000c1'),
         ('00000000-0000-4000-8000-0000000000d2', '{BENCH_ENTITY}', '{w2}', 'MAIN', true,
          '00000000-0000-4000-8000-0000000000c1');
INSERT INTO parties (party_id, entity_id, display_name, party_kind, status, created_command_id,
  created_by_kind, created_by_id)
  VALUES ('00000000-0000-4000-8000-0000000000f1', '{BENCH_ENTITY}', 'Bench vendor', 'ORGANIZATION',
          'ACTIVE', '00000000-0000-4000-8000-0000000000c1', 'USER',
          '00000000-0000-4000-8000-0000000000c1'),
         ('00000000-0000-4000-8000-0000000000f2', '{BENCH_ENTITY}', 'Bench customer', 'ORGANIZATION',
          'ACTIVE', '00000000-0000-4000-8000-0000000000c1', 'USER',
          '00000000-0000-4000-8000-0000000000c1');
COMMIT;"#,
            w1 = BENCH_WAREHOUSES[0],
            w2 = BENCH_WAREHOUSES[1],
        ),
    )
    .await
    .expect("reference rows");
}

/// Seed items `from..=to`: each with a catalog item, stock at both warehouses
/// (six receipts and two issues apiece), a reorder rule at each warehouse, an open
/// purchase order, a purchase order received in full, a confirmed sales order
/// and a delivery that completed it. Quantities are fixed so the figures are known.
async fn seed_turnaround_items(
    dedicated: &sea_orm::DatabaseConnection,
    schema: &str,
    from: i64,
    to: i64,
) {
    ConnectionTrait::execute_unprepared(
        dedicated,
        &format!(
            r#"BEGIN;
SET LOCAL search_path TO "{schema}", public;
SET LOCAL session_replication_role = replica;
CREATE TEMP TABLE bench_items ON COMMIT DROP AS
  SELECT g AS n, md5('item' || g)::uuid AS item_id, md5('cat' || g)::uuid AS catalog_id,
         md5('po-open' || g)::uuid AS po_open, md5('po-done' || g)::uuid AS po_done,
         md5('so' || g)::uuid AS so_id
  FROM generate_series({from}, {to}) AS g;
INSERT INTO inv_items (item_id, entity_id, sku, name, base_uom, stock_policy, inventory_account_id,
  cogs_account_id, adjustment_account_id, created_command_id)
  SELECT item_id, '{BENCH_ENTITY}'::uuid, 'B-' || n, 'Bench item ' || n, 'EA', 'NON_NEGATIVE',
         (SELECT id FROM chart_of_accounts WHERE account_number = '1300'),
         (SELECT id FROM chart_of_accounts WHERE account_number = '5100'),
         (SELECT id FROM chart_of_accounts WHERE account_number = '5999'),
         '00000000-0000-4000-8000-0000000000c1'::uuid FROM bench_items;
INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label, inv_item_id)
  SELECT catalog_id, '{BENCH_ENTITY}'::uuid, 'B-' || n, 'Bench item ' || n, item_id FROM bench_items;
CREATE TEMP TABLE bench_sites ON COMMIT DROP AS
  SELECT w.warehouse_id, w.location_id FROM (VALUES
    ('{w1}'::uuid, '00000000-0000-4000-8000-0000000000d1'::uuid),
    ('{w2}'::uuid, '00000000-0000-4000-8000-0000000000d2'::uuid)) AS w(warehouse_id, location_id);
INSERT INTO inv_stock_balances (entity_id, item_id, warehouse_id, location_id, qty_physical, value,
  unit_cost)
  SELECT '{BENCH_ENTITY}'::uuid, i.item_id, s.warehouse_id, s.location_id, 20, 200, 10
  FROM bench_items i CROSS JOIN bench_sites s;
INSERT INTO inv_stock_movements (movement_id, entity_id, item_id, warehouse_id, location_id, seq, kind,
  qty_delta, value_delta, unit_cost, qty_after, value_after, accounting_date, costing_policy_id,
  command_id)
  SELECT md5(i.item_id::text || s.warehouse_id::text || m)::uuid, '{BENCH_ENTITY}'::uuid, i.item_id,
         s.warehouse_id, s.location_id, m,
         CASE WHEN m <= 6 THEN 'RECEIPT' ELSE 'ISSUE' END,
         CASE WHEN m <= 6 THEN 10 ELSE -20 END, CASE WHEN m <= 6 THEN 100 ELSE -200 END, 10, 20, 200,
         DATE '2026-01-01' + (m * 20), '00000000-0000-4000-8000-0000000000b1',
         '00000000-0000-4000-8000-0000000000c1'::uuid
  FROM bench_items i CROSS JOIN bench_sites s CROSS JOIN generate_series(1, 8) AS m;
INSERT INTO inv_replenishment_rules (entity_id, item_id, warehouse_id, reorder_point, reorder_qty,
  lead_time_days, preferred_vendor_party_id, created_command_id, updated_command_id)
  SELECT '{BENCH_ENTITY}'::uuid, i.item_id, s.warehouse_id, 25, 10, 7,
         '00000000-0000-4000-8000-0000000000f1'::uuid, '00000000-0000-4000-8000-0000000000c1'::uuid,
         '00000000-0000-4000-8000-0000000000c1'::uuid
  FROM bench_items i CROSS JOIN bench_sites s;
INSERT INTO proc_purchase_orders (po_id, entity_id, party_id, po_ref, po_ref_norm, currency,
  committed_total, committed_amount, lifecycle, created_command_id)
  SELECT po_open, '{BENCH_ENTITY}'::uuid, '00000000-0000-4000-8000-0000000000f1'::uuid, 'BO-' || n, 'BO-' || n,
         'EUR', 20, 20, 'APPROVED', '00000000-0000-4000-8000-0000000000c1'::uuid FROM bench_items
  UNION ALL
  SELECT po_done, '{BENCH_ENTITY}'::uuid, '00000000-0000-4000-8000-0000000000f1'::uuid, 'BD-' || n, 'BD-' || n,
         'EUR', 20, 20, 'RECEIVED', '00000000-0000-4000-8000-0000000000c1'::uuid FROM bench_items;
INSERT INTO proc_po_lines (po_line_id, entity_id, po_id, seq, line_kind, description, catalog_item_id,
  uom_code, ordered_qty, unit_price, extended_amount, received_qty, receivable_ceiling)
  SELECT md5(po_open::text)::uuid, '{BENCH_ENTITY}'::uuid, po_open, 1, 'GOODS', 'Open line', catalog_id,
         'EA', 10, 2, 20, 0, 10 FROM bench_items
  UNION ALL
  SELECT md5(po_done::text)::uuid, '{BENCH_ENTITY}'::uuid, po_done, 1, 'GOODS', 'Done line', catalog_id,
         'EA', 10, 2, 20, 10, 10 FROM bench_items;
INSERT INTO proc_po_events (event_id, entity_id, po_id, seq, kind, command_id, created_at)
  SELECT md5('ev-open' || n)::uuid, '{BENCH_ENTITY}'::uuid, po_open, 1, 'APPROVED',
         '00000000-0000-4000-8000-0000000000c1'::uuid, TIMESTAMPTZ '2026-02-01 12:00:00+00'
  FROM bench_items
  UNION ALL
  SELECT md5('ev-done' || n)::uuid, '{BENCH_ENTITY}'::uuid, po_done, 1, 'APPROVED',
         '00000000-0000-4000-8000-0000000000c1'::uuid, TIMESTAMPTZ '2026-02-01 12:00:00+00'
  FROM bench_items;
INSERT INTO proc_receipts (receipt_id, entity_id, po_id, doc_kind, receipt_ref, ref_norm, doc_date,
  recorded_by_id, recorded_by_kind, lifecycle, created_command_id)
  SELECT md5('rc' || n)::uuid, '{BENCH_ENTITY}'::uuid, po_done, 'RECEIPT', 'R-' || n, 'R-' || n,
         DATE '2026-02-10', '00000000-0000-4000-8000-0000000000c1'::uuid, 'USER', 'POSTED',
         '00000000-0000-4000-8000-0000000000c1'::uuid FROM bench_items;
INSERT INTO proc_receipt_lines (receipt_line_id, entity_id, receipt_id, po_line_id, seq, kind,
  quantity, unit_price, value_amount)
  SELECT md5('rcl' || n)::uuid, '{BENCH_ENTITY}'::uuid, md5('rc' || n)::uuid, md5(po_done::text)::uuid, 1,
         'GOODS_RECEIPT', 10, 2, 20 FROM bench_items;
INSERT INTO sales_orders (sales_order_id, entity_id, book_id, party_id, order_number, order_date,
  currency, warehouse_id, lifecycle, ordered_total, created_command_id, created_by_kind, created_by_id)
  SELECT so_id, '{BENCH_ENTITY}'::uuid, '00000000-0000-4000-8000-0000000000b2'::uuid,
         '00000000-0000-4000-8000-0000000000f2', 'SO-' || n, DATE '2026-02-01', 'EUR', '{w1}',
         'CONFIRMED', 50, '00000000-0000-4000-8000-0000000000c1'::uuid, 'USER',
         '00000000-0000-4000-8000-0000000000c1'::uuid FROM bench_items;
INSERT INTO sales_order_lines (sales_line_id, entity_id, sales_order_id, seq, catalog_item_id,
  inv_item_id, description, uom_code, ordered_qty, base_qty_per_uom, unit_price, extended_amount,
  delivered_qty)
  SELECT md5('sl' || n)::uuid, '{BENCH_ENTITY}'::uuid, so_id, 1, catalog_id, item_id, 'Sold line', 'EA',
         10, 1, 5, 50, 5 FROM bench_items;
INSERT INTO sales_deliveries (delivery_id, entity_id, source_kind, sales_order_id, doc_kind,
  delivery_ref, delivery_date, warehouse_id, book_id, created_command_id)
  SELECT md5('dl' || n)::uuid, '{BENCH_ENTITY}'::uuid, 'SALES_ORDER', so_id, 'DELIVERY', 'D-' || n,
         DATE '2026-02-12', '{w1}', '00000000-0000-4000-8000-0000000000b2'::uuid,
         '00000000-0000-4000-8000-0000000000c1'::uuid FROM bench_items;
INSERT INTO sales_delivery_lines (delivery_line_id, entity_id, delivery_id, seq, sales_line_id, qty)
  SELECT md5('dll' || n)::uuid, '{BENCH_ENTITY}'::uuid, md5('dl' || n)::uuid, 1, md5('sl' || n)::uuid, 10
  FROM bench_items;
COMMIT;"#,
            w1 = BENCH_WAREHOUSES[0],
            w2 = BENCH_WAREHOUSES[1],
        ),
    )
    .await
    .expect("turnaround items");
}

/// The turnaround reads (inventory spec S10) stay bounded as the data grows: each
/// answers in a fixed number of statements however many items, movements and
/// orders there are, and the larger data set is answered in bounded time. The
/// figures come out as the seeded quantities say they must.
///
/// Validates: Requirements 6.2, 6.3, 6.4 (the reads are computed on read).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn turnaround_reads_stay_bounded_as_data_grows() {
    if common::docker_tests_disabled() {
        return;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    let schema = "tenant_bench_turnaround";
    let (_container, registry) = bench_tenant(schema).await;
    let dedicated = registry.dedicated_tenant_pool_connection().await.unwrap();
    seed_turnaround_reference(&dedicated, schema).await;
    let entity: uuid::Uuid = BENCH_ENTITY.parse().unwrap();
    let from = chrono::NaiveDate::from_ymd_opt(2026, 2, 1).unwrap();
    let to = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();

    eprintln!("\n=== perf bench: turnaround reads ===");
    let mut measured: Vec<[u64; 5]> = Vec::new();
    let mut last_millis = 0u64;
    for (label, upto) in [("40 items", 40i64), ("160 items", 160i64)] {
        let first = if upto == 40 { 1 } else { 41 };
        seed_turnaround_items(&dedicated, schema, first, upto).await;
        ConnectionTrait::execute_unprepared(&dedicated, &format!(r#"ANALYZE "{schema}".inv_stock_movements"#))
            .await
            .unwrap();
        let tx = dedicated.begin().await.unwrap();
        ConnectionTrait::execute_unprepared(
            &tx,
            &format!(r#"SET LOCAL search_path TO "{schema}", public"#),
        )
        .await
        .unwrap();
        use core_lib::finance::inventory::turnaround_data as data;
        let (reorder_stats, reorder) =
            core_lib::db::observe::track(data::reorder_report(&tx, &entity, None, None)).await;
        let (turns_stats, figures) =
            core_lib::db::observe::track(data::turnaround(&tx, &entity, from, to, None, None)).await;
        let (aging_stats, aging) =
            core_lib::db::observe::track(data::stock_aging(&tx, &entity, today, None, None)).await;
        let (order_stats, orders) =
            core_lib::db::observe::track(data::order_cycle(&tx, &entity, from, to, None, None))
                .await;
        let (po_stats, pos) =
            core_lib::db::observe::track(data::po_cycle(&tx, &entity, from, to, None, None)).await;
        tx.rollback().await.ok();

        let reorder = reorder.expect("reorder report");
        let figures = figures.expect("turnaround");
        let aging = aging.expect("aging");
        let orders = orders.expect("order cycle");
        let pos = pos.expect("po cycle");
        for (name, stats) in [
            ("reorder_suggestions", &reorder_stats),
            ("turnaround", &turns_stats),
            ("stock_aging", &aging_stats),
            ("order_cycle", &order_stats),
            ("po_cycle", &po_stats),
        ] {
            eprintln!(
                "  {label} {name}: {} stmts, {} db_ms",
                stats.statements,
                stats.db_millis()
            );
        }
        measured.push([
            reorder_stats.statements,
            turns_stats.statements,
            aging_stats.statements,
            order_stats.statements,
            po_stats.statements,
        ]);
        last_millis = [&reorder_stats, &turns_stats, &aging_stats, &order_stats, &po_stats]
            .iter()
            .map(|s| s.db_millis())
            .max()
            .unwrap();

        // The answers are the seeded quantities, at either size.
        let n = upto;
        assert_eq!(reorder.lines.len() as i64, 2 * n, "a line per rule");
        assert!(reorder.exceptions.is_empty());
        // 20 on hand and 10 on order at each warehouse; 5 still to deliver on the
        // sales order placed at the first warehouse, so projected is 25 there
        // (at the reorder point of 25, so due) and 30 at the second.
        assert!(reorder
            .lines
            .iter()
            .all(|l| l.on_order == rust_decimal::Decimal::from(10)));
        assert_eq!(
            reorder.lines.iter().filter(|l| l.suggested_qty.is_some()).count() as i64,
            n,
            "the first warehouse's rules are due, the second's are not"
        );
        // Two issues of 200 at each of the two warehouses, in the range.
        assert_eq!(figures.cogs, rust_decimal::Decimal::from(800 * n));
        assert_eq!(aging.rows.len() as i64, 2 * n);
        assert_eq!(orders.overall.as_ref().map(|o| i64::from(o.count)), Some(n));
        assert_eq!(pos.overall.as_ref().map(|o| i64::from(o.count)), Some(n));
    }
    assert_eq!(
        measured[0], measured[1],
        "a read's statement count grew with the data: {measured:?}"
    );
    assert!(
        measured[1].iter().all(|n| *n <= 2),
        "unbounded statement count: {measured:?}"
    );
    assert!(
        last_millis <= 5_000,
        "a turnaround read took {last_millis} ms at 160 items"
    );
}
