//! Database-backed proofs for inventory and order turnaround (roadmap Phase 6,
//! `.kiro/specs/inventory-orders/`). Slice S1, stock setup: warehouse listing
//! and deactivation (Property 1), role defaults and the account-role
//! migration (Property 2), and entity isolation of the new command
//! (Property 25, deactivate part). Slice S4, receive and return goods:
//! atomic receipts (Property 4), GRNI that ties out (Property 5) and entity
//! isolation of the receive command (Property 25, receive part). Slice S6,
//! sales orders: quantity invariants over any life of an order (Property 7),
//! entity isolation of the order commands (Property 25, order part) and the
//! order commands, guards and reads (`tests/support/sales_orders_cases.rs`).
//! Slice S7, deliveries, returns and the invoice from an order: the order
//! invariants again over real deliveries and returns (Property 7), delivery
//! conservation (Property 8), forward-only returns (Property 9), derived and
//! bounded invoiced quantity (Property 10), lock order with a no-deadlock run
//! (Property 23) and entity isolation of the delivery commands (Property 25,
//! delivery part), in `tests/support/sales_deliveries_cases.rs`.
//! Slice S8, fulfilment that moves stock: the derived, monotonic fulfilment
//! state of an invoice with stock lines (Property 11) and the fulfil command's
//! refusals, returns, lock order and race, in `tests/support/fulfil_cases.rs`.
//! Slice S10, turnaround: reorder rules and their command, projected available
//! and the price source (Property 13), entity isolation of the rule command
//! (Property 25, replenishment part), and the turns, aging and cycle reads, in
//! `tests/support/turnaround_cases.rs`.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test inventory_orders_db
//! ```
//!
//! With the host unset every test prints a notice and passes. The assertions
//! live in `tests/support/inventory_orders_cases.rs`, shared with the
//! container suite (`tests-container/tests/inventory_orders.rs`). Here proptest
//! generates the scenarios (at least 100 cases each, no deadline); the
//! container crate has no proptest and walks the same scenario space
//! exhaustively.

#[path = "support/inventory_orders_cases.rs"]
mod cases;

use cases::{Tenant, World};
use core_lib::auth::TenantContext;
use core_lib::config::{DbTarget, Settings};
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, TransactionTrait};
use sea_orm_migration::MigratorTrait;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// harness (same shape as party_item_data_db.rs)
// ---------------------------------------------------------------------------

struct TestDb {
    admin: DatabaseConnection,
    name: String,
    registry: DbRegistry,
}

impl TestDb {
    async fn create() -> Option<TestDb> {
        let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
            eprintln!("inventory_orders_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
            return None;
        };
        let port: u16 = std::env::var("LEDGERMIND_TEST_PG_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(5432);
        let user = std::env::var("LEDGERMIND_TEST_PG_USER").unwrap_or_else(|_| "postgres".into());
        let password = std::env::var("LEDGERMIND_TEST_PG_PASSWORD").unwrap_or_default();
        let target = |db: &str| DbTarget::new(&host, port, db, &user, &password);
        let admin = Database::connect(target("postgres").url())
            .await
            .expect("connect to the admin database");
        let name = format!("lm_io_{}", &Uuid::new_v4().simple().to_string()[..12]);
        admin
            .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
            .await
            .expect("create the scratch database");
        let settings = Settings {
            global_catalog: target(&name),
            tenant_pool: target(&name),
        };
        let registry = DbRegistry::from_settings(&settings)
            .await
            .expect("registry");
        registry
            .catalog
            .execute_unprepared(
                "CREATE EXTENSION IF NOT EXISTS \"uuid-ossp\" WITH SCHEMA public; \
                 CREATE SCHEMA IF NOT EXISTS global_catalog;",
            )
            .await
            .expect("extension and schema");
        global_catalog_migration::Migrator::up(&registry.catalog, None)
            .await
            .expect("global catalog migrates");
        registry
            .catalog
            .execute_unprepared(authorization::ddl::CATALOG_DDL)
            .await
            .expect("catalog authorization ddl");
        Some(TestDb {
            admin,
            name,
            registry,
        })
    }

    async fn finish(self) {
        let TestDb {
            admin,
            name,
            registry,
        } = self;
        drop(registry);
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }
}

async fn setup_tenant(db: &TestDb) -> Tenant {
    let reg = &db.registry;
    let tenant_id = Uuid::new_v4();
    let schema = format!("tenant_{}", &tenant_id.simple().to_string()[..10]);
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id,name,tier,db_connection_string,target_schema_name) \
             VALUES ('{tenant_id}','Inventory','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    let provisioned = provision_startup_pool_tenant(reg, tenant_id, &schema)
        .await
        .expect("provision");
    assert!(provisioned.success, "{provisioned:?}");
    reg.tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO {schema}.workspace_preferences \
             (base_currency,country,fiscal_year_start_month,business_type) VALUES ('EUR','DE',1,'service')"
        ))
        .await
        .unwrap();
    let owner = Uuid::new_v4();
    let approver = Uuid::new_v4();
    let scopes = format!(
        "ARRAY[{}]::text[]",
        OWNER_SCOPES
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    );
    for user in [owner, approver] {
        reg.catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{user}','{user}@inventory.test','!external-auth','','')"
            ))
            .await
            .unwrap();
        reg.catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
                 VALUES ('{user}','{tenant_id}','COMPANY_OWNER',{scopes})"
            ))
            .await
            .unwrap();
    }
    let clerk = Uuid::new_v4();
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{clerk}','{clerk}@inventory.test','!external-auth','','')"
        ))
        .await
        .unwrap();
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{clerk}','{tenant_id}','DATA_ENTRY',ARRAY['ledger:read','ledger:write']::text[])"
        ))
        .await
        .unwrap();
    let mapped = identity::map_existing_tenant(reg, tenant_id)
        .await
        .expect("map tenant");
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.unwrap();
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .unwrap();
    let book = context::provision_primary_book(&tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("book");
    tx.commit().await.unwrap();

    let context_of = |user: Uuid| TenantContext {
        user_id: user.to_string(),
        tenant_id: tenant_id.to_string(),
        schema_name: schema.clone(),
        scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
    };
    let selection = authorization::RequestSelection {
        entity_id: Some(mapped.entity_id),
        book_id: Some(book.id),
        correlation_id: Some("inventory-orders".into()),
        causation_id: None,
    };
    let tctx = context_of(owner);
    let ctx = authorization::resolve_rest(reg, &tctx, &selection)
        .await
        .expect("owner context");
    let approver = authorization::resolve_rest(reg, &context_of(approver), &selection)
        .await
        .expect("approver context");
    let clerk = authorization::resolve_rest(
        reg,
        &TenantContext {
            scopes: vec!["ledger:read".into(), "ledger:write".into()],
            ..context_of(clerk)
        },
        &selection,
    )
    .await
    .expect("clerk context");
    Tenant {
        schema,
        tctx,
        ctx,
        approver,
        clerk,
    }
}

/// Drive `case` with at least 100 proptest-generated values. The cases are
/// async and share one tenant, so the runner (which is synchronous) hands each
/// value to the surrounding runtime.
fn run_generated<S, F, Fut>(strategy: S, handle: &tokio::runtime::Handle, case: F)
where
    S: Strategy,
    F: Fn(S::Value) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let mut runner = TestRunner::new(Config {
        cases: 100,
        failure_persistence: None,
        ..Config::default()
    });
    runner
        .run(&strategy, |value| {
            tokio::task::block_in_place(|| handle.block_on(case(value)));
            Ok(())
        })
        .unwrap_or_else(|e| panic!("{e}"));
}

// ---------------------------------------------------------------------------
// the properties
// ---------------------------------------------------------------------------

fn scenario() -> impl Strategy<Value = cases::P1Scenario> {
    (
        0u8..=3,
        0u8..=3,
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
    )
        .prop_map(
            |(received, dispatch_out, cancel_out, dispatch_in, receive_in, extra_location)| {
                cases::P1Scenario {
                    received,
                    dispatch_out,
                    cancel_out,
                    dispatch_in,
                    receive_in,
                    extra_location,
                }
            },
        )
}

/// Property 1: Warehouse listing and deactivation.
///
/// Validates: Requirements 1.1, 1.2, 10.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_1_warehouse_listing_and_deactivation() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world: World = cases::world(&db.registry, &tenant, true).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w) = (&db.registry, &tenant, &world);
    run_generated(scenario(), &handle, |sc| async move {
        cases::p1_case(reg, t, w, &sc).await
    });
    db.finish().await;
}

/// Property 1, concurrency: deactivation and receipt cannot both win.
///
/// Validates: Requirement 1.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_1_deactivation_never_strands_stock() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::p1_deactivation_never_strands_stock(&db.registry, &tenant, &world).await;
    db.finish().await;
}

/// A deactivated warehouse keeps its code: creating one under it is refused.
///
/// Validates: Requirement 1.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_1_create_under_a_deactivated_code_is_refused() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::p1_create_under_a_deactivated_code_is_refused(&db.registry, &tenant, &world).await;
    db.finish().await;
}

/// Property 2: Role defaults never guess.
///
/// Validates: Requirements 1.3, 1.5.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_2_role_defaults_never_guess() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w) = (&db.registry, &tenant, &world);
    run_generated(0u8..16, &handle, |mask| async move {
        cases::p2_case(reg, t, w, mask).await
    });
    db.finish().await;
}

#[tokio::test]
async fn property_2_the_costing_policy_is_reported_only_once_chosen() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    cases::p2_policy_is_reported_only_once_chosen(&db.registry, &tenant).await;
    db.finish().await;
}

#[tokio::test]
async fn property_2_migration_keeps_fx_and_intercompany_mappings() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    cases::p2_migration_keeps_every_existing_mapping(&db.registry, &tenant).await;
    db.finish().await;
}

/// Property 25, deactivate part: a foreign or unknown warehouse id is the same
/// `not_found`.
///
/// Validates: Requirement 10.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_25_deactivate_refuses_another_entitys_warehouse() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w) = (&db.registry, &tenant, &world);
    run_generated(any::<u128>(), &handle, |bits| async move {
        cases::p25_case(reg, t, w, Uuid::from_u128(bits)).await
    });
    db.finish().await;
}

/// Property 3: Count adjustments apply only to the stock they saw.
///
/// Validates: Requirement 2.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_3_count_adjustments_apply_only_to_the_stock_they_saw() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w) = (&db.registry, &tenant, &world);
    run_generated(
        (0u8..=3, -3i8..=3, 0u8..5),
        &handle,
        |(seen, delta, change)| async move {
            let scenario = cases::P3Scenario {
                seen,
                delta,
                change: cases::P3Change::from_index(change),
            };
            cases::p3_case(reg, t, w, &scenario).await
        },
    );
    db.finish().await;
}

/// Property 3, the other side: a version is only checked when one is given.
///
/// Validates: Requirement 2.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_3_a_version_is_only_checked_when_given() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::p3_a_version_is_only_checked_when_given(&db.registry, &tenant, &world).await;
    db.finish().await;
}

/// A write-off or revaluation carries a reason, recorded on its journal.
///
/// Validates: Requirement 2.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adjustment_reason_is_written_to_the_journal() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::s2_adjustment_reason_is_written_to_the_journal(&db.registry, &tenant, &world).await;
    db.finish().await;
}

/// The purchase order reads (S3) return only the caller's entity, keep exact
/// quantities, count progress in lines and flag a stocked receipt.
///
/// Validates: Requirements 3.1, 3.8, 10.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn purchase_order_reads_are_entity_scoped_and_report_progress() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::s3_purchase_order_reads_are_entity_scoped_and_report_progress(
        &db.registry,
        &tenant,
        &world,
    )
    .await;
    db.finish().await;
}

/// A page of orders, receipts or lines starts at the newest (or first) row and
/// the cursor reaches every row once, even with more rows than a page holds.
///
/// Validates: Requirements 3.1, 3.8.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paged_purchase_reads_start_at_the_newest_rows() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::s3_paged_purchase_reads_start_at_the_newest_rows(&db.registry, &tenant, &world).await;
    db.finish().await;
}

// ---------------------------------------------------------------------------
// S4: receive and return goods
// ---------------------------------------------------------------------------

/// A world without opening stock (GRNI starts at zero), with the S4 additions.
async fn s4_world(db: &TestDb, tenant: &Tenant) -> (World, cases::S4) {
    let world = cases::world(&db.registry, tenant, false).await;
    let s4 = cases::s4_setup(&db.registry, tenant, &world).await;
    (world, s4)
}

/// Property 4: Receipt and stock-in are atomic and idempotent.
///
/// Validates: Requirements 3.3, 3.4, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_4_receipt_and_stock_in_are_atomic_and_idempotent() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s) = (&db.registry, &tenant, &world, &s4);
    run_generated(
        (
            proptest::collection::vec((0u8..5, 1u8..=4), 2..=4),
            any::<bool>(),
        ),
        &handle,
        |(lines, over_tolerance)| async move {
            let scenario = cases::P4Scenario {
                lines: lines
                    .into_iter()
                    .map(|(kind, qty)| (cases::LineMix::from_index(kind), qty))
                    .collect(),
                over_tolerance,
            };
            cases::p4_case(reg, t, w, s, &scenario).await
        },
    );
    db.finish().await;
}

/// Property 5: GRNI ties out.
///
/// Validates: Requirements 3.3, 3.5, 3.6.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_5_grni_ties_out() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s) = (&db.registry, &tenant, &world, &s4);
    run_generated(
        (
            proptest::collection::vec((0u8..5, 0u8..3, 0u8..3), 1..=7),
            [0u8..15, 0u8..15, 0u8..15, 0u8..15],
        ),
        &handle,
        |(ops, prices)| async move {
            cases::p5_case(reg, t, w, s, &cases::P5Scenario { ops, prices }).await
        },
    );
    db.finish().await;
}

/// Property 6: a parked match blocks bill posting.
///
/// Validates: Requirement 3.7.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_6_a_parked_match_blocks_bill_posting() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s) = (&db.registry, &tenant, &world, &s4);
    run_generated(
        (0u8..6, any::<bool>(), any::<bool>(), 0u8..3),
        &handle,
        |(over, matched, match_first, decision)| async move {
            cases::p6_case(
                reg,
                t,
                w,
                s,
                &cases::P6Scenario {
                    over,
                    matched,
                    match_first,
                    decision,
                },
            )
            .await
        },
    );
    db.finish().await;
}

/// Property 25, receive part: another entity's purchase order, order line,
/// warehouse, location or book is the same `not_found` as an unknown one.
///
/// Validates: Requirement 10.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_25_receive_refuses_another_entitys_ids() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    let foreign = cases::s4_foreign_setup(&db.registry, &tenant, &world, &s4).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s, f) = (&db.registry, &tenant, &world, &s4, &foreign);
    run_generated(
        (any::<u128>(), any::<bool>()),
        &handle,
        |(bits, ret)| async move {
            cases::p25_receive_case(reg, t, w, s, f, Uuid::from_u128(bits), ret).await
        },
    );
    db.finish().await;
}

/// GRNI and the stock-adjustment account come from the caller or the roles.
///
/// Validates: Requirements 1.3, 3.3, 3.5.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn receipt_accounts_come_from_the_caller_or_the_roles() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    cases::s4_accounts_come_from_the_caller_or_the_roles(&db.registry, &tenant, &world, &s4).await;
    db.finish().await;
}

/// A stock line needs a warehouse; a repeated reference is a conflict.
///
/// Validates: Requirement 3.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stock_lines_need_a_warehouse_and_a_repeated_reference_is_a_conflict() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    cases::s4_stock_lines_need_a_warehouse_and_a_repeated_reference_is_a_conflict(
        &db.registry,
        &tenant,
        &world,
        &s4,
    )
    .await;
    db.finish().await;
}

/// A vendor return is bounded by the stock on hand.
///
/// Validates: Requirement 3.5.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_vendor_return_is_bounded_by_the_stock_on_hand() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    cases::s4_a_vendor_return_is_bounded_by_the_stock_on_hand(&db.registry, &tenant, &world, &s4)
        .await;
    db.finish().await;
}

/// A return waits until every receipt of the order is in stock.
///
/// Validates: Requirements 3.3, 3.5.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_return_waits_until_every_receipt_is_in_stock() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    cases::s4_a_return_waits_until_every_receipt_is_in_stock(&db.registry, &tenant, &world, &s4)
        .await;
    db.finish().await;
}

/// Goods post in the order's own book and the functional currency.
///
/// Validates: Requirements 3.3, 3.5.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn goods_post_in_the_orders_book_and_the_functional_currency() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    cases::s4_goods_post_in_the_orders_book_and_the_functional_currency(
        &db.registry,
        &tenant,
        &world,
        &s4,
    )
    .await;
    db.finish().await;
}

/// Single-line movements keep their identities; multi-line receives get one each.
///
/// Validates: Requirement 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn single_line_movements_keep_their_identities() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    cases::s4_single_line_movements_keep_their_identities(&db.registry, &tenant, &world, &s4).await;
    db.finish().await;
}

/// The reads behind the bill and order screens are scoped to the entity and
/// report each match, its lines, the receipts that can fund it, the tolerance
/// and the part of a line booked to goods received not invoiced.
///
/// Validates: Requirements 3.6, 3.7, 3.8, 10.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn match_reads_are_entity_scoped_and_report_state() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s4) = s4_world(&db, &tenant).await;
    cases::s5_match_reads_are_entity_scoped_and_report_state(&db.registry, &tenant, &world, &s4)
        .await;
    db.finish().await;
}

// ---------------------------------------------------------------------------
// S6: sales orders
// ---------------------------------------------------------------------------

/// A world with a costing policy and opening stock, with the S6 additions.
async fn s6_world(db: &TestDb, tenant: &Tenant) -> (World, cases::sales::S6) {
    let world = cases::world(&db.registry, tenant, true).await;
    let s6 = cases::sales::s6_setup(&db.registry, tenant, &world).await;
    (world, s6)
}

/// One step of a generated order life: mostly deliveries and returns, with
/// every operation (confirm, deliver, return, cancel, close, update) possible.
fn p7_step() -> impl Strategy<Value = (u8, u8, u8)> {
    (
        prop_oneof![
            4 => Just(1u8),
            2 => Just(2u8),
            1 => 0u8..6,
        ],
        0u8..3,
        0u8..6,
    )
}

/// Property 7: Sales-order quantity invariants.
///
/// Validates: Requirements 4.1, 4.2, 4.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_7_sales_order_quantity_invariants() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6) = s6_world(&db, &tenant).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s) = (&db.registry, &tenant, &world, &s6);
    run_generated(
        (
            proptest::collection::vec((0u8..3, 0u8..6), 1..=3),
            any::<bool>(),
            any::<bool>(),
            proptest::collection::vec(p7_step(), 2..=9),
        ),
        &handle,
        |(lines, reserve, confirm_first, steps)| async move {
            let mut ops = Vec::new();
            if confirm_first {
                ops.push((0u8, 0u8, 1u8));
            }
            ops.extend(steps);
            let scenario = cases::sales::P7Scenario {
                lines,
                reserve,
                ops,
            };
            cases::sales::p7_case(reg, t, w, s, &scenario).await
        },
    );
    db.finish().await;
}

/// Property 25, order part: another entity's customer, warehouse, catalog item,
/// book or order is the same `not_found` as an unknown one.
///
/// Validates: Requirement 10.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_25_orders_refuse_another_entitys_ids() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6) = s6_world(&db, &tenant).await;
    let foreign = cases::sales::s6_foreign_setup(&db.registry, &tenant, &world).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s, f) = (&db.registry, &tenant, &world, &s6, &foreign);
    run_generated(any::<u128>(), &handle, |bits| async move {
        cases::sales::p25_orders_case(reg, t, w, s, f, Uuid::from_u128(bits)).await
    });
    db.finish().await;
}

/// Create and update: refusals, exact money, the version check.
///
/// Validates: Requirements 4.1, 4.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sales_order_create_and_update_validate_and_version() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6) = s6_world(&db, &tenant).await;
    cases::sales::s6_create_and_update_validate_and_version(&db.registry, &tenant, &world, &s6)
        .await;
    db.finish().await;
}

/// Confirm: numbers, frozen stock links, opt-in reservations, rollback.
///
/// Validates: Requirements 4.1, 4.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sales_order_confirm_numbers_freezes_stock_and_reserves() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6) = s6_world(&db, &tenant).await;
    cases::sales::s6_confirm_numbers_freezes_stock_and_reserves(&db.registry, &tenant, &world, &s6)
        .await;
    db.finish().await;
}

/// Confirm warns when credit is stretched and never refuses.
///
/// Validates: Requirement 4.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sales_order_credit_warning_warns_and_never_refuses() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6) = s6_world(&db, &tenant).await;
    cases::sales::s6_credit_warning_warns_and_never_refuses(&db.registry, &tenant, &world, &s6)
        .await;
    db.finish().await;
}

/// Cancel and close release what they hold and cancel what is outstanding.
///
/// Validates: Requirements 4.1, 4.2, 4.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sales_order_cancel_and_close_release_what_they_hold() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6) = s6_world(&db, &tenant).await;
    cases::sales::s6_cancel_and_close_release_what_they_hold(&db.registry, &tenant, &world, &s6)
        .await;
    db.finish().await;
}

/// The database holds the order rules against any other writer.
///
/// Validates: Requirements 4.1, 4.2, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sales_order_guards_hold_in_the_database() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6) = s6_world(&db, &tenant).await;
    cases::sales::s6_guards_hold_in_the_database(&db.registry, &tenant, &world, &s6).await;
    db.finish().await;
}

/// The order reads are scoped to the entity, exact, filtered and paged.
///
/// Validates: Requirements 4.1, 10.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sales_order_reads_are_entity_scoped_and_report_state() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6) = s6_world(&db, &tenant).await;
    let foreign = cases::sales::s6_foreign_setup(&db.registry, &tenant, &world).await;
    cases::sales::s6_reads_are_entity_scoped_and_report_state(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &foreign,
    )
    .await;
    db.finish().await;
}

/// The sales order migration can be run twice.
///
/// Validates: Requirement 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sales_order_migration_is_idempotent() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6) = s6_world(&db, &tenant).await;
    cases::sales::s6_migration_is_idempotent(&db.registry, &tenant, &world, &s6).await;
    db.finish().await;
}

// ---------------------------------------------------------------------------
// S7: deliveries, returns and the invoice drafted from an order
// ---------------------------------------------------------------------------

type S7World = (World, cases::sales::S6, cases::sales::deliveries::S7);

/// A world with a costing policy and opening stock, the customers and items of
/// S6, and the invoice roles, vendor and purchasing account of S7.
async fn s7_world(db: &TestDb, tenant: &Tenant) -> S7World {
    let world = cases::world(&db.registry, tenant, true).await;
    let s6 = cases::sales::s6_setup(&db.registry, tenant, &world).await;
    let s7 = cases::sales::deliveries::s7_setup(&db.registry, tenant, &world, &s6).await;
    (world, s6, s7)
}

/// Property 8: Delivery conservation.
///
/// Validates: Requirements 4.3, 4.4, 5.1.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_8_delivery_conservation() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s, d) = (&db.registry, &tenant, &world, &s6, &s7);
    run_generated(
        (
            proptest::collection::vec((0u8..3, 0u8..6), 2..=4),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            proptest::collection::vec(0u8..8, 1..=4),
        ),
        &handle,
        |(lines, reserve, other_site, release, parts)| async move {
            let scenario = cases::sales::deliveries::P8Scenario {
                lines,
                reserve,
                other_site,
                release,
                parts,
            };
            cases::sales::deliveries::p8_case(reg, t, w, s, d, &scenario).await
        },
    );
    db.finish().await;
}

/// Property 9: Returns are forward-only and never over-reverse.
///
/// Validates: Requirement 4.5.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_9_returns_are_forward_only_and_never_over_reverse() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s, d) = (&db.registry, &tenant, &world, &s6, &s7);
    run_generated(
        (
            any::<bool>(),
            0u8..7,
            (0u8..8, 0u8..8),
            proptest::collection::vec(0u8..9, 0..=5),
        ),
        &handle,
        |(box_kind, qty, costs, returns)| async move {
            let scenario = cases::sales::deliveries::P9Scenario {
                box_kind,
                qty,
                costs,
                returns,
            };
            cases::sales::deliveries::p9_case(reg, t, w, s, d, &scenario).await
        },
    );
    db.finish().await;
}

/// Property 10: Invoiced quantity is derived and bounded.
///
/// Validates: Requirements 4.6, 4.7.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_10_invoiced_quantity_is_derived_and_bounded() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s, d) = (&db.registry, &tenant, &world, &s6, &s7);
    run_generated(
        (
            proptest::collection::vec((0u8..3, 0u8..5), 1..=3),
            proptest::collection::vec(
                (
                    prop_oneof![3 => Just(0u8), 2 => Just(1u8), 3 => Just(2u8), 1 => Just(3u8), 2 => Just(4u8)],
                    0u8..3,
                    0u8..5,
                ),
                3..=10,
            ),
        ),
        &handle,
        |(lines, ops)| async move {
            let scenario = cases::sales::deliveries::P10Scenario { lines, ops };
            cases::sales::deliveries::p10_case(reg, t, w, s, d, &scenario).await
        },
    );
    db.finish().await;
}

/// Property 23: Lock order. Every multi-line command takes its locks in the
/// documented order, under any order its lines are named in.
///
/// Validates: Requirements 3.3, 4.4, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_23_lock_order() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s, d) = (&db.registry, &tenant, &world, &s6, &s7);
    run_generated(
        (
            proptest::collection::vec((0u8..3, 0u8..4), 1..=3),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            proptest::collection::vec(0u8..4, 1..=4),
        ),
        &handle,
        |(lines, reserve, other_site, reversed, receipt)| async move {
            let scenario = cases::sales::deliveries::P23Scenario {
                lines,
                reserve,
                other_site,
                reversed,
                receipt,
            };
            cases::sales::deliveries::p23_case(reg, t, w, s, d, &scenario).await
        },
    );
    db.finish().await;
}

/// Property 23, concurrency: sixteen deliveries and receipts over overlapping
/// items, lines named in opposite orders, complete without a deadlock.
///
/// Validates: Requirements 3.3, 4.4, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_23_concurrent_commands_do_not_deadlock() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::p23_concurrent_commands_do_not_deadlock(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
    )
    .await;
    db.finish().await;
}

/// Property 25, delivery part: another entity's order, line, warehouse,
/// location, book, delivery or delivery line is the same `not_found` as an
/// unknown one.
///
/// Validates: Requirement 10.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_25_deliveries_refuse_another_entitys_ids() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let foreign = cases::sales::s6_foreign_setup(&db.registry, &tenant, &world).await;
    let other =
        cases::sales::deliveries::s7_foreign_setup(&db.registry, &tenant, &world, &foreign).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s, d, f, o) = (&db.registry, &tenant, &world, &s6, &s7, &foreign, &other);
    run_generated(any::<u128>(), &handle, |bits| async move {
        cases::sales::deliveries::p25_deliveries_case(reg, t, w, s, d, f, o, Uuid::from_u128(bits))
            .await
    });
    db.finish().await;
}

/// Delivery refusals leave nothing behind; a plain line moves no stock;
/// references; the location named; another book; a closed order.
///
/// Validates: Requirements 4.3, 4.4, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deliveries_validate_reference_and_place() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::s7_deliveries_validate_reference_and_place(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
    )
    .await;
    db.finish().await;
}

/// Return refusals, plain lines, references, a return of a return, replay.
///
/// Validates: Requirements 4.5, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn returns_validate_reference_and_replay() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::s7_returns_validate_reference_and_replay(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
    )
    .await;
    db.finish().await;
}

/// The invoice drafted from an order bills what was delivered and not invoiced.
///
/// Validates: Requirements 4.6, 4.7.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invoice_from_an_order_bills_what_was_delivered() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::s7_invoice_from_an_order(&db.registry, &tenant, &world, &s6, &s7)
        .await;
    db.finish().await;
}

/// Issue refuses an invoice line that names no order line of the entity.
///
/// Validates: Requirements 4.7, 10.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn issue_refuses_lines_without_an_order_line() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let foreign = cases::sales::s6_foreign_setup(&db.registry, &tenant, &world).await;
    cases::sales::deliveries::s7_issue_refuses_lines_without_an_order_line(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
        &foreign,
    )
    .await;
    db.finish().await;
}

/// Issuing an invoice locks each order's header, then the named lines by seq.
///
/// Validates: Requirements 4.7, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn issue_locks_the_order_then_its_lines_by_seq() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::s7_issue_locks_the_order_then_its_lines_by_seq(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
    )
    .await;
    db.finish().await;
}

/// The delivery reads are scoped to the entity and report names, value and
/// what returns took back.
///
/// Validates: Requirements 4.4, 4.5, 10.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delivery_reads_are_entity_scoped_and_report_state() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let foreign = cases::sales::s6_foreign_setup(&db.registry, &tenant, &world).await;
    let other =
        cases::sales::deliveries::s7_foreign_setup(&db.registry, &tenant, &world, &foreign).await;
    cases::sales::deliveries::s7_delivery_reads_are_entity_scoped_and_report_state(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
        &other,
    )
    .await;
    db.finish().await;
}

// ---------------------------------------------------------------------------
// S8: fulfilment that moves stock
// ---------------------------------------------------------------------------

/// Property 11: Fulfilment state is derived and monotonic.
///
/// Validates: Requirements 5.1, 5.2, 5.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_11_fulfilment_state_is_derived_and_monotonic() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s, d) = (&db.registry, &tenant, &world, &s6, &s7);
    run_generated(
        (
            proptest::collection::vec((0u8..3, 0u8..5), 1..=3),
            proptest::collection::vec((0u8..5, 0u8..8, 0u8..8), 1..=8),
        ),
        &handle,
        |(lines, steps)| async move {
            let scenario = cases::sales::deliveries::fulfil::P11Scenario { lines, steps };
            cases::sales::deliveries::fulfil::p11_case(reg, t, w, s, d, &scenario).await
        },
    );
    db.finish().await;
}

/// The fulfil command refuses what it should, writes nothing when it does, and
/// walks an invoice to FULFILLED with the cost posted.
///
/// Validates: Requirements 5.1, 5.2, 5.3, 5.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fulfil_validates_and_walks_an_invoice_to_fulfilled() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::fulfil::s8_fulfil_validates_and_walks(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
    )
    .await;
    db.finish().await;
}

/// Returns of an invoice's deliveries restock and reverse cost without touching
/// the fulfilment row.
///
/// Validates: Requirement 5.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn returns_of_invoice_deliveries_leave_fulfilment_alone() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::fulfil::s8_returns_of_invoice_deliveries(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
    )
    .await;
    db.finish().await;
}

/// The invoice page's reads report the fulfilment state, the stock lines and
/// the invoice's deliveries, scoped to the entity.
///
/// Validates: Requirements 5.3, 10.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invoice_reads_report_what_was_delivered_and_returned() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let foreign =
        cases::sales::deliveries::fulfil::s8_foreign_setup(&db.registry, &tenant, &world).await;
    cases::sales::deliveries::fulfil::s9_invoice_reads_report_state(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
        &foreign,
    )
    .await;
    db.finish().await;
}

/// Lines a sales order sourced keep the old fulfil.
///
/// Validates: Requirements 5.1, 5.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn order_sourced_invoice_lines_keep_the_old_fulfil() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::fulfil::s8_order_sourced_lines_keep_the_old_fulfil(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
    )
    .await;
    db.finish().await;
}

/// A fulfil locks the fulfilment row, the profile, the balances sorted, then
/// the journals.
///
/// Validates: Requirements 5.1, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fulfil_takes_its_locks_in_order() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::fulfil::s8_fulfil_lock_order(&db.registry, &tenant, &world, &s6, &s7)
        .await;
    db.finish().await;
}

/// Racing fulfils deliver once.
///
/// Validates: Requirements 5.1, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_fulfils_deliver_once() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    cases::sales::deliveries::fulfil::s8_concurrent_fulfils_deliver_once(
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
    )
    .await;
    db.finish().await;
}

/// Property 25, fulfil part: `commercial.document.fulfill` with lines refuses an
/// invoice, line, warehouse, location or book of another entity exactly as it
/// refuses an unknown id.
///
/// Validates: Requirement 10.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_25_fulfil_refuses_another_entitys_ids() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let (world, s6, s7) = s7_world(&db, &tenant).await;
    let foreign = cases::sales::s6_foreign_setup(&db.registry, &tenant, &world).await;
    let other =
        cases::sales::deliveries::s7_foreign_setup(&db.registry, &tenant, &world, &foreign).await;
    let invoice =
        cases::sales::deliveries::fulfil::s8_foreign_setup(&db.registry, &tenant, &world).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w, s, d, f, o, i) = (
        &db.registry,
        &tenant,
        &world,
        &s6,
        &s7,
        &foreign,
        &other,
        &invoice,
    );
    run_generated(any::<u128>(), &handle, |bits| async move {
        cases::sales::deliveries::fulfil::p25_fulfil_case(
            reg,
            t,
            w,
            s,
            d,
            f,
            o,
            i,
            Uuid::from_u128(bits),
        )
        .await
    });
    db.finish().await;
}

// ---------------------------------------------------------------------------
// slice S10: turnaround
// ---------------------------------------------------------------------------

fn po_spec() -> impl Strategy<Value = cases::turnaround::PoSpec> {
    (
        0u8..8,
        0u8..3,
        1u8..=30,
        0u8..=30,
        0u8..=10,
        0u8..=10,
        1u32..=200_000,
        0u8..=200,
        any::<bool>(),
    )
        .prop_map(
            |(
                lifecycle,
                unit,
                ordered,
                received,
                returned,
                cancelled,
                price,
                approved_day,
                preferred_vendor,
            )| {
                cases::turnaround::PoSpec {
                    lifecycle,
                    unit,
                    ordered,
                    received,
                    returned,
                    cancelled,
                    price,
                    approved_day,
                    preferred_vendor,
                }
            },
        )
}

fn so_spec() -> impl Strategy<Value = cases::turnaround::SoSpec> {
    (
        0u8..6,
        0u8..3,
        any::<bool>(),
        1u8..=20,
        0u8..=20,
        0u8..=10,
        0u8..=10,
        any::<bool>(),
    )
        .prop_map(
            |(lifecycle, place, boxed, ordered, delivered, returned, cancelled, reserve)| {
                cases::turnaround::SoSpec {
                    lifecycle,
                    place,
                    boxed,
                    ordered,
                    delivered,
                    returned,
                    cancelled,
                    reserve,
                }
            },
        )
}

fn p13_scenario() -> impl Strategy<Value = cases::turnaround::P13Scenario> {
    (
        0u8..=60,
        0u8..=40,
        0u8..=80,
        1u8..=25,
        proptest::collection::vec(po_spec(), 0..4),
        proptest::collection::vec(so_spec(), 0..4),
        any::<bool>(),
        0u16..=365,
    )
        .prop_map(
            |(physical, reserved, point, qty, pos, orders, preferred, lead_time)| {
                cases::turnaround::P13Scenario {
                    physical,
                    reserved,
                    point,
                    qty,
                    pos,
                    orders,
                    preferred,
                    lead_time,
                }
            },
        )
}

/// Property 13: Projected available and price source.
///
/// Validates: Requirements 6.2, 6.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_13_projected_available_and_price_source() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w) = (&db.registry, &tenant, &world);
    run_generated(p13_scenario(), &handle, |sc| async move {
        cases::turnaround::p13_case(reg, t, w, &sc).await
    });
    db.finish().await;
}

/// The last vendor price comes only from orders a person approved.
///
/// Validates: Requirement 6.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_last_price_comes_only_from_approved_orders() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::turnaround::s10_price_comes_only_from_approved_orders(&db.registry, &tenant, &world)
        .await;
    db.finish().await;
}

/// The rule command: validation, versions, replay, clear, the table's guards and
/// a race of two first creates.
///
/// Validates: Requirements 6.1, 10.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replenishment_rules_validate_version_and_replay() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::turnaround::s10_replenishment_set_validates_versions_and_replays(
        &db.registry,
        &tenant,
        &world,
    )
    .await;
    db.finish().await;
}

/// Property 25, replenishment part: `inventory.replenishment.set` refuses an
/// item, warehouse or vendor of another entity exactly as it refuses an unknown
/// id.
///
/// Validates: Requirement 10.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_25_replenishment_refuses_another_entitys_ids() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    let handle = tokio::runtime::Handle::current();
    let (reg, t, w) = (&db.registry, &tenant, &world);
    run_generated(any::<u128>(), &handle, |bits| async move {
        cases::turnaround::p25_replenishment_case(reg, t, w, Uuid::from_u128(bits)).await
    });
    db.finish().await;
}

/// Turns and days on hand are computed from the movement spine.
///
/// Validates: Requirements 6.3, 6.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn turnaround_figures_come_from_the_movement_spine() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::turnaround::s10_turnaround_figures_come_from_the_movement_spine(
        &db.registry,
        &tenant,
        &world,
    )
    .await;
    db.finish().await;
}

/// Aging assigns the on-hand stock to the newest receipts first.
///
/// Validates: Requirement 6.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stock_aging_assigns_the_newest_receipts_first() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::turnaround::s10_stock_aging_assigns_the_newest_receipts_first(
        &db.registry,
        &tenant,
        &world,
    )
    .await;
    db.finish().await;
}

/// The order cycle counts the delivery that completed each line.
///
/// Validates: Requirement 6.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_order_cycle_counts_the_delivery_that_completed_each_line() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::turnaround::s10_order_cycle_counts_the_delivery_that_completed_each_line(
        &db.registry,
        &tenant,
        &world,
    )
    .await;
    db.finish().await;
}

/// The purchase cycle counts the receipt that completed each line.
///
/// Validates: Requirement 6.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_purchase_cycle_counts_the_receipt_that_completed_each_line() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::turnaround::s10_po_cycle_counts_the_receipt_that_completed_each_line(
        &db.registry,
        &tenant,
        &world,
    )
    .await;
    db.finish().await;
}

/// The replenishment migration is idempotent.
///
/// Validates: Requirement 6.1.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replenishment_migration_is_idempotent() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let tenant = setup_tenant(&db).await;
    let world = cases::world(&db.registry, &tenant, true).await;
    cases::turnaround::s10_replenishment_migration_is_idempotent(&db.registry, &tenant, &world)
        .await;
    db.finish().await;
}
