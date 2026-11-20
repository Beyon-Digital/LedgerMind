//! Container-suite proofs for inventory and order turnaround (roadmap Phase 6,
//! `.kiro/specs/inventory-orders/`), slices S1 (stock setup), S4 (receive and
//! return goods), S6 (sales orders) and S7 (deliveries, returns and the invoice
//! from an order), S8 (fulfilment that moves stock) and S10 (turnaround: reorder
//! rules, suggestions, turns, aging and cycles). The assertions live
//! in `tests/support/inventory_orders_cases.rs` and are shared with
//! `tests/inventory_orders_db.rs`, so the same checks run here against a
//! Docker-provisioned PostgreSQL. This crate has no proptest, so each
//! generated scenario space is walked exhaustively instead (every warehouse
//! life, every subset of the four roles, a spread of random ids).

mod common;
mod finance_harness;

#[path = "../../tests/support/inventory_orders_cases.rs"]
mod cases;

use cases::Tenant;
use finance_harness::fixtures::FinanceHarness;
use sea_orm::ConnectionTrait;
use uuid::Uuid;

use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;

fn skip() -> bool {
    common::docker_tests_disabled()
}

async fn tenant(harness: &FinanceHarness, label: &str) -> Tenant {
    let fixture = harness.pool_tenant(label).await;
    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");
    harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('EUR','DE',1,'service')",
            fixture.table("workspace_preferences")
        ))
        .await
        .expect("workspace preferences seed");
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
        harness
            .registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{user}','{user}@inventory.test','!external-auth','','')"
            ))
            .await
            .unwrap();
        harness
            .registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.tenant_assignments \
                 (user_id,tenant_id,assigned_role,granted_scopes) \
                 VALUES ('{user}','{}','COMPANY_OWNER',{scopes})",
                fixture.tenant_id
            ))
            .await
            .unwrap();
    }
    let clerk = Uuid::new_v4();
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{clerk}','{clerk}@inventory.test','!external-auth','','')"
        ))
        .await
        .unwrap();
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{clerk}','{}','DATA_ENTRY',ARRAY['ledger:read','ledger:write']::text[])",
            fixture.tenant_id
        ))
        .await
        .unwrap();
    let mapped = identity::map_existing_tenant(&harness.registry, fixture.tenant_id)
        .await
        .expect("map tenant");
    let ht = harness.begin_tx(&fixture).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.commit().await.expect("book commit");
    let selection = authorization::RequestSelection {
        entity_id: Some(mapped.entity_id),
        book_id: Some(book.id),
        correlation_id: Some("inventory-orders".into()),
        causation_id: None,
    };
    let tctx = fixture.ctx(&owner.to_string());
    let ctx = authorization::resolve_rest(&harness.registry, &tctx, &selection)
        .await
        .expect("owner context");
    let approver = authorization::resolve_rest(
        &harness.registry,
        &fixture.ctx(&approver.to_string()),
        &selection,
    )
    .await
    .expect("approver context");
    let mut clerk_ctx = fixture.ctx(&clerk.to_string());
    clerk_ctx.scopes = vec!["ledger:read".into(), "ledger:write".into()];
    let clerk = authorization::resolve_rest(&harness.registry, &clerk_ctx, &selection)
        .await
        .expect("clerk context");
    Tenant {
        schema: fixture.schema.clone(),
        tctx,
        ctx,
        approver,
        clerk,
    }
}

async fn boot(label: &str) -> Option<(FinanceHarness, Tenant)> {
    if skip() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return None;
    }
    let harness = FinanceHarness::boot(label).await?;
    let t = tenant(&harness, label).await;
    Some((harness, t))
}

/// Property 1: Warehouse listing and deactivation, over every distinct
/// normalised warehouse life.
#[tokio::test]
async fn property_1_warehouse_listing_and_deactivation() {
    let Some((h, t)) = boot("inv-p1").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    for scenario in cases::P1Scenario::all() {
        cases::p1_case(&h.registry, &t, &world, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 1, concurrency: deactivation and receipt cannot both win.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_1_deactivation_never_strands_stock() {
    let Some((h, t)) = boot("inv-p1-race").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::p1_deactivation_never_strands_stock(&h.registry, &t, &world).await;
    h.shutdown().await;
}

/// A deactivated warehouse keeps its code: creating one under it is refused.
#[tokio::test]
async fn property_1_create_under_a_deactivated_code_is_refused() {
    let Some((h, t)) = boot("inv-p1-reuse").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::p1_create_under_a_deactivated_code_is_refused(&h.registry, &t, &world).await;
    h.shutdown().await;
}

/// Property 2: every subset of the four stock roles.
#[tokio::test]
async fn property_2_role_defaults_never_guess() {
    let Some((h, t)) = boot("inv-p2").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    for mask in 0u8..16 {
        cases::p2_case(&h.registry, &t, &world, mask).await;
    }
    h.shutdown().await;
}

#[tokio::test]
async fn property_2_the_costing_policy_is_reported_only_once_chosen() {
    let Some((h, t)) = boot("inv-p2-policy").await else {
        return;
    };
    cases::p2_policy_is_reported_only_once_chosen(&h.registry, &t).await;
    h.shutdown().await;
}

#[tokio::test]
async fn property_2_migration_keeps_fx_and_intercompany_mappings() {
    let Some((h, t)) = boot("inv-p2-m1").await else {
        return;
    };
    cases::p2_migration_keeps_every_existing_mapping(&h.registry, &t).await;
    h.shutdown().await;
}

/// Property 25, deactivate part, over the extremes and a spread of ids.
#[tokio::test]
async fn property_25_deactivate_refuses_another_entitys_warehouse() {
    let Some((h, t)) = boot("inv-p25").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    let mut ids = vec![Uuid::nil(), Uuid::from_u128(u128::MAX)];
    ids.extend(
        (1u128..=12)
            .map(|i| Uuid::from_u128(i.wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835))),
    );
    for id in ids {
        cases::p25_case(&h.registry, &t, &world, id).await;
    }
    h.shutdown().await;
}

/// Property 3: every normalised count against every kind of change.
#[tokio::test]
async fn property_3_count_adjustments_apply_only_to_the_stock_they_saw() {
    let Some((h, t)) = boot("inv-p3").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    for scenario in cases::P3Scenario::all() {
        cases::p3_case(&h.registry, &t, &world, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 3, the other side: a version is only checked when one is given.
#[tokio::test]
async fn property_3_a_version_is_only_checked_when_given() {
    let Some((h, t)) = boot("inv-p3-opt").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::p3_a_version_is_only_checked_when_given(&h.registry, &t, &world).await;
    h.shutdown().await;
}

/// A write-off or revaluation carries a reason, recorded on its journal.
#[tokio::test]
async fn adjustment_reason_is_written_to_the_journal() {
    let Some((h, t)) = boot("inv-s2-reason").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::s2_adjustment_reason_is_written_to_the_journal(&h.registry, &t, &world).await;
    h.shutdown().await;
}

/// The purchase order reads (S3) return only the caller's entity, keep exact
/// quantities, count progress in lines and flag a stocked receipt.
#[tokio::test]
async fn purchase_order_reads_are_entity_scoped_and_report_progress() {
    let Some((h, t)) = boot("inv-s3-reads").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::s3_purchase_order_reads_are_entity_scoped_and_report_progress(&h.registry, &t, &world)
        .await;
    h.shutdown().await;
}

/// A page of orders, receipts or lines starts at the newest (or first) row and
/// the cursor reaches every row once, even with more rows than a page holds.
#[tokio::test]
async fn paged_purchase_reads_start_at_the_newest_rows() {
    let Some((h, t)) = boot("inv-s3-paging").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::s3_paged_purchase_reads_start_at_the_newest_rows(&h.registry, &t, &world).await;
    h.shutdown().await;
}

// ---------------------------------------------------------------------------
// S4: receive and return goods
// ---------------------------------------------------------------------------

/// A world without opening stock (GRNI starts at zero), with the S4 additions.
async fn s4_world(h: &FinanceHarness, t: &Tenant) -> (cases::World, cases::S4) {
    let world = cases::world(&h.registry, t, false).await;
    let s4 = cases::s4_setup(&h.registry, t, &world).await;
    (world, s4)
}

/// Property 4, over every ordered pair of line kinds and a spread of longer
/// receipts, parked on tolerance or not.
#[tokio::test]
async fn property_4_receipt_and_stock_in_are_atomic_and_idempotent() {
    let Some((h, t)) = boot("inv-p4").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    for scenario in cases::P4Scenario::all() {
        cases::p4_case(&h.registry, &t, &world, &s4, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 5, over every operation sequence of up to three steps (bills included) and a few
/// longer lives.
#[tokio::test]
async fn property_5_grni_ties_out() {
    let Some((h, t)) = boot("inv-p5").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    for scenario in cases::P5Scenario::all() {
        cases::p5_case(&h.registry, &t, &world, &s4, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 6: a parked match blocks bill posting, over every distinct life of
/// a bill (matched or not, in or out of tolerance, matched before or after
/// approval, each decision).
#[tokio::test]
async fn property_6_a_parked_match_blocks_bill_posting() {
    let Some((h, t)) = boot("inv-p6").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    for scenario in cases::P6Scenario::all() {
        cases::p6_case(&h.registry, &t, &world, &s4, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 25, receive part, over the extremes and a spread of ids, for both
/// receipts and returns.
#[tokio::test]
async fn property_25_receive_refuses_another_entitys_ids() {
    let Some((h, t)) = boot("inv-p25-receive").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    let foreign = cases::s4_foreign_setup(&h.registry, &t, &world, &s4).await;
    let mut ids = vec![Uuid::nil(), Uuid::from_u128(u128::MAX)];
    ids.extend(
        (1u128..=6)
            .map(|i| Uuid::from_u128(i.wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835))),
    );
    for id in ids {
        for ret in [false, true] {
            cases::p25_receive_case(&h.registry, &t, &world, &s4, &foreign, id, ret).await;
        }
    }
    h.shutdown().await;
}

/// GRNI and the stock-adjustment account come from the caller or the roles.
#[tokio::test]
async fn receipt_accounts_come_from_the_caller_or_the_roles() {
    let Some((h, t)) = boot("inv-s4-accounts").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    cases::s4_accounts_come_from_the_caller_or_the_roles(&h.registry, &t, &world, &s4).await;
    h.shutdown().await;
}

/// A stock line needs a warehouse; a repeated reference is a conflict.
#[tokio::test]
async fn stock_lines_need_a_warehouse_and_a_repeated_reference_is_a_conflict() {
    let Some((h, t)) = boot("inv-s4-warehouse").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    cases::s4_stock_lines_need_a_warehouse_and_a_repeated_reference_is_a_conflict(
        &h.registry,
        &t,
        &world,
        &s4,
    )
    .await;
    h.shutdown().await;
}

/// A vendor return is bounded by the stock on hand.
#[tokio::test]
async fn a_vendor_return_is_bounded_by_the_stock_on_hand() {
    let Some((h, t)) = boot("inv-s4-bound").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    cases::s4_a_vendor_return_is_bounded_by_the_stock_on_hand(&h.registry, &t, &world, &s4).await;
    h.shutdown().await;
}

/// A return waits until every receipt of the order is in stock.
#[tokio::test]
async fn a_return_waits_until_every_receipt_is_in_stock() {
    let Some((h, t)) = boot("inv-s4-wait").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    cases::s4_a_return_waits_until_every_receipt_is_in_stock(&h.registry, &t, &world, &s4).await;
    h.shutdown().await;
}

/// Goods post in the order's own book and the functional currency.
#[tokio::test]
async fn goods_post_in_the_orders_book_and_the_functional_currency() {
    let Some((h, t)) = boot("inv-s4-book").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    cases::s4_goods_post_in_the_orders_book_and_the_functional_currency(
        &h.registry,
        &t,
        &world,
        &s4,
    )
    .await;
    h.shutdown().await;
}

/// Single-line movements keep their identities; multi-line receives get one each.
#[tokio::test]
async fn single_line_movements_keep_their_identities() {
    let Some((h, t)) = boot("inv-s4-ids").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    cases::s4_single_line_movements_keep_their_identities(&h.registry, &t, &world, &s4).await;
    h.shutdown().await;
}

/// The reads behind the bill and order screens are scoped to the entity and
/// report each match, its lines, the receipts that can fund it, the tolerance
/// and the part of a line booked to goods received not invoiced.
#[tokio::test]
async fn match_reads_are_entity_scoped_and_report_state() {
    let Some((h, t)) = boot("inv-s5-reads").await else {
        return;
    };
    let (world, s4) = s4_world(&h, &t).await;
    cases::s5_match_reads_are_entity_scoped_and_report_state(&h.registry, &t, &world, &s4).await;
    h.shutdown().await;
}

// ---------------------------------------------------------------------------
// S6: sales orders
// ---------------------------------------------------------------------------

/// A world with a costing policy and opening stock, with the S6 additions.
async fn s6_world(h: &FinanceHarness, t: &Tenant) -> (cases::World, cases::sales::S6) {
    let world = cases::world(&h.registry, t, true).await;
    let s6 = cases::sales::s6_setup(&h.registry, t, &world).await;
    (world, s6)
}

/// Property 7: sales-order quantity invariants, over every pair of steps from a
/// draft, every sequence of three order-moving steps from a confirmed order, and
/// a spread of longer lives, with one, two and three lines.
#[tokio::test]
async fn property_7_sales_order_quantity_invariants() {
    let Some((h, t)) = boot("inv-p7").await else {
        return;
    };
    let (world, s6) = s6_world(&h, &t).await;
    for scenario in cases::sales::P7Scenario::all() {
        cases::sales::p7_case(&h.registry, &t, &world, &s6, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 25, order part, over the extremes and a spread of ids.
#[tokio::test]
async fn property_25_orders_refuse_another_entitys_ids() {
    let Some((h, t)) = boot("inv-p25-orders").await else {
        return;
    };
    let (world, s6) = s6_world(&h, &t).await;
    let foreign = cases::sales::s6_foreign_setup(&h.registry, &t, &world).await;
    let mut ids = vec![Uuid::nil(), Uuid::from_u128(u128::MAX)];
    ids.extend(
        (1u128..=6)
            .map(|i| Uuid::from_u128(i.wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835))),
    );
    for id in ids {
        cases::sales::p25_orders_case(&h.registry, &t, &world, &s6, &foreign, id).await;
    }
    h.shutdown().await;
}

/// Create and update: refusals, exact money, the version check.
#[tokio::test]
async fn sales_order_create_and_update_validate_and_version() {
    let Some((h, t)) = boot("inv-s6-create").await else {
        return;
    };
    let (world, s6) = s6_world(&h, &t).await;
    cases::sales::s6_create_and_update_validate_and_version(&h.registry, &t, &world, &s6).await;
    h.shutdown().await;
}

/// Confirm: numbers, frozen stock links, opt-in reservations, rollback.
#[tokio::test]
async fn sales_order_confirm_numbers_freezes_stock_and_reserves() {
    let Some((h, t)) = boot("inv-s6-confirm").await else {
        return;
    };
    let (world, s6) = s6_world(&h, &t).await;
    cases::sales::s6_confirm_numbers_freezes_stock_and_reserves(&h.registry, &t, &world, &s6).await;
    h.shutdown().await;
}

/// Confirm warns when credit is stretched and never refuses.
#[tokio::test]
async fn sales_order_credit_warning_warns_and_never_refuses() {
    let Some((h, t)) = boot("inv-s6-credit").await else {
        return;
    };
    let (world, s6) = s6_world(&h, &t).await;
    cases::sales::s6_credit_warning_warns_and_never_refuses(&h.registry, &t, &world, &s6).await;
    h.shutdown().await;
}

/// Cancel and close release what they hold and cancel what is outstanding.
#[tokio::test]
async fn sales_order_cancel_and_close_release_what_they_hold() {
    let Some((h, t)) = boot("inv-s6-end").await else {
        return;
    };
    let (world, s6) = s6_world(&h, &t).await;
    cases::sales::s6_cancel_and_close_release_what_they_hold(&h.registry, &t, &world, &s6).await;
    h.shutdown().await;
}

/// The database holds the order rules against any other writer.
#[tokio::test]
async fn sales_order_guards_hold_in_the_database() {
    let Some((h, t)) = boot("inv-s6-guards").await else {
        return;
    };
    let (world, s6) = s6_world(&h, &t).await;
    cases::sales::s6_guards_hold_in_the_database(&h.registry, &t, &world, &s6).await;
    h.shutdown().await;
}

/// The order reads are scoped to the entity, exact, filtered and paged.
#[tokio::test]
async fn sales_order_reads_are_entity_scoped_and_report_state() {
    let Some((h, t)) = boot("inv-s6-reads").await else {
        return;
    };
    let (world, s6) = s6_world(&h, &t).await;
    let foreign = cases::sales::s6_foreign_setup(&h.registry, &t, &world).await;
    cases::sales::s6_reads_are_entity_scoped_and_report_state(
        &h.registry,
        &t,
        &world,
        &s6,
        &foreign,
    )
    .await;
    h.shutdown().await;
}

/// The sales order migration can be run twice.
#[tokio::test]
async fn sales_order_migration_is_idempotent() {
    let Some((h, t)) = boot("inv-s6-migration").await else {
        return;
    };
    let (world, s6) = s6_world(&h, &t).await;
    cases::sales::s6_migration_is_idempotent(&h.registry, &t, &world, &s6).await;
    h.shutdown().await;
}

// ---------------------------------------------------------------------------
// S7: deliveries, returns and the invoice drafted from an order
// ---------------------------------------------------------------------------

type S7World = (cases::World, cases::sales::S6, cases::sales::deliveries::S7);

/// A world with a costing policy and opening stock, the customers and items of
/// S6, and the invoice roles, vendor and purchasing account of S7.
async fn s7_world(h: &FinanceHarness, t: &Tenant) -> S7World {
    let world = cases::world(&h.registry, t, true).await;
    let s6 = cases::sales::s6_setup(&h.registry, t, &world).await;
    let s7 = cases::sales::deliveries::s7_setup(&h.registry, t, &world, &s6).await;
    (world, s6, s7)
}

/// Property 8: delivery conservation, over every pair of line kinds with each
/// combination of reserving, the other site and releasing, and longer orders.
#[tokio::test]
async fn property_8_delivery_conservation() {
    let Some((h, t)) = boot("inv-p8").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    for scenario in cases::sales::deliveries::P8Scenario::all() {
        cases::sales::deliveries::p8_case(&h.registry, &t, &world, &s6, &s7, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 9: returns are forward-only and never over-reverse.
#[tokio::test]
async fn property_9_returns_are_forward_only_and_never_over_reverse() {
    let Some((h, t)) = boot("inv-p9").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    for scenario in cases::sales::deliveries::P9Scenario::all() {
        cases::sales::deliveries::p9_case(&h.registry, &t, &world, &s6, &s7, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 10: invoiced quantity is derived and bounded.
#[tokio::test]
async fn property_10_invoiced_quantity_is_derived_and_bounded() {
    let Some((h, t)) = boot("inv-p10").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    for scenario in cases::sales::deliveries::P10Scenario::all() {
        cases::sales::deliveries::p10_case(&h.registry, &t, &world, &s6, &s7, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 23: every multi-line command takes its locks in the documented
/// order, under any order its lines are named in.
#[tokio::test]
async fn property_23_lock_order() {
    let Some((h, t)) = boot("inv-p23").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    for scenario in cases::sales::deliveries::P23Scenario::all() {
        cases::sales::deliveries::p23_case(&h.registry, &t, &world, &s6, &s7, &scenario).await;
    }
    h.shutdown().await;
}

/// Property 23, concurrency: sixteen deliveries and receipts over overlapping
/// items, lines named in opposite orders, complete without a deadlock.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_23_concurrent_commands_do_not_deadlock() {
    let Some((h, t)) = boot("inv-p23-race").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::p23_concurrent_commands_do_not_deadlock(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
    )
    .await;
    h.shutdown().await;
}

/// Property 25, delivery part, over the extremes and a spread of ids.
#[tokio::test]
async fn property_25_deliveries_refuse_another_entitys_ids() {
    let Some((h, t)) = boot("inv-p25-deliveries").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    let foreign = cases::sales::s6_foreign_setup(&h.registry, &t, &world).await;
    let other = cases::sales::deliveries::s7_foreign_setup(&h.registry, &t, &world, &foreign).await;
    let mut ids = vec![Uuid::nil(), Uuid::from_u128(u128::MAX)];
    ids.extend(
        (1u128..=6)
            .map(|i| Uuid::from_u128(i.wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835))),
    );
    for id in ids {
        cases::sales::deliveries::p25_deliveries_case(
            &h.registry,
            &t,
            &world,
            &s6,
            &s7,
            &foreign,
            &other,
            id,
        )
        .await;
    }
    h.shutdown().await;
}

/// Delivery refusals leave nothing behind; a plain line moves no stock;
/// references; the location named; another book; a closed order.
#[tokio::test]
async fn deliveries_validate_reference_and_place() {
    let Some((h, t)) = boot("inv-s7-deliveries").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::s7_deliveries_validate_reference_and_place(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
    )
    .await;
    h.shutdown().await;
}

/// Return refusals, plain lines, references, a return of a return, replay.
#[tokio::test]
async fn returns_validate_reference_and_replay() {
    let Some((h, t)) = boot("inv-s7-returns").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::s7_returns_validate_reference_and_replay(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
    )
    .await;
    h.shutdown().await;
}

/// The invoice drafted from an order bills what was delivered and not invoiced.
#[tokio::test]
async fn invoice_from_an_order_bills_what_was_delivered() {
    let Some((h, t)) = boot("inv-s7-invoice").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::s7_invoice_from_an_order(&h.registry, &t, &world, &s6, &s7).await;
    h.shutdown().await;
}

/// Issue refuses an invoice line that names no order line of the entity.
#[tokio::test]
async fn issue_refuses_lines_without_an_order_line() {
    let Some((h, t)) = boot("inv-s7-issue").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    let foreign = cases::sales::s6_foreign_setup(&h.registry, &t, &world).await;
    cases::sales::deliveries::s7_issue_refuses_lines_without_an_order_line(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
        &foreign,
    )
    .await;
    h.shutdown().await;
}

/// Issuing an invoice locks each order's header, then the named lines by seq.
#[tokio::test]
async fn issue_locks_the_order_then_its_lines_by_seq() {
    let Some((h, t)) = boot("inv-s7-issue-locks").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::s7_issue_locks_the_order_then_its_lines_by_seq(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
    )
    .await;
    h.shutdown().await;
}

/// The delivery reads are scoped to the entity and report names, value and what
/// returns took back.
#[tokio::test]
async fn delivery_reads_are_entity_scoped_and_report_state() {
    let Some((h, t)) = boot("inv-s7-reads").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    let foreign = cases::sales::s6_foreign_setup(&h.registry, &t, &world).await;
    let other = cases::sales::deliveries::s7_foreign_setup(&h.registry, &t, &world, &foreign).await;
    cases::sales::deliveries::s7_delivery_reads_are_entity_scoped_and_report_state(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
        &other,
    )
    .await;
    h.shutdown().await;
}

// ---------------------------------------------------------------------------
// S8: fulfilment that moves stock
// ---------------------------------------------------------------------------

/// Property 11: fulfilment state is derived and monotonic, over every one-line
/// and two-line mix of kinds driven by scripts that deliver in one go and in
/// parts, return before and after FULFILLED, and make every refusal.
#[tokio::test]
async fn property_11_fulfilment_state_is_derived_and_monotonic() {
    let Some((h, t)) = boot("inv-p11").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    for scenario in cases::sales::deliveries::fulfil::P11Scenario::all() {
        cases::sales::deliveries::fulfil::p11_case(&h.registry, &t, &world, &s6, &s7, &scenario)
            .await;
    }
    h.shutdown().await;
}

/// The fulfil command refuses what it should, writes nothing when it does, and
/// walks an invoice to FULFILLED with the cost posted.
#[tokio::test]
async fn fulfil_validates_and_walks_an_invoice_to_fulfilled() {
    let Some((h, t)) = boot("inv-s8-walk").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::fulfil::s8_fulfil_validates_and_walks(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
    )
    .await;
    h.shutdown().await;
}

/// Returns of an invoice's deliveries restock and reverse cost without touching
/// the fulfilment row.
#[tokio::test]
async fn returns_of_invoice_deliveries_leave_fulfilment_alone() {
    let Some((h, t)) = boot("inv-s8-returns").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::fulfil::s8_returns_of_invoice_deliveries(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
    )
    .await;
    h.shutdown().await;
}

/// The invoice page's reads report the fulfilment state, the stock lines and
/// the invoice's deliveries, scoped to the entity.
#[tokio::test]
async fn invoice_reads_report_what_was_delivered_and_returned() {
    let Some((h, t)) = boot("inv-s9-reads").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    let foreign = cases::sales::deliveries::fulfil::s8_foreign_setup(&h.registry, &t, &world).await;
    cases::sales::deliveries::fulfil::s9_invoice_reads_report_state(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
        &foreign,
    )
    .await;
    h.shutdown().await;
}

/// Lines a sales order sourced keep the old fulfil.
#[tokio::test]
async fn order_sourced_invoice_lines_keep_the_old_fulfil() {
    let Some((h, t)) = boot("inv-s8-order").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::fulfil::s8_order_sourced_lines_keep_the_old_fulfil(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
    )
    .await;
    h.shutdown().await;
}

/// A fulfil locks the fulfilment row, the profile, the balances sorted, then the
/// journals.
#[tokio::test]
async fn fulfil_takes_its_locks_in_order() {
    let Some((h, t)) = boot("inv-s8-locks").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::fulfil::s8_fulfil_lock_order(&h.registry, &t, &world, &s6, &s7)
        .await;
    h.shutdown().await;
}

/// Racing fulfils deliver once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_fulfils_deliver_once() {
    let Some((h, t)) = boot("inv-s8-race").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    cases::sales::deliveries::fulfil::s8_concurrent_fulfils_deliver_once(
        &h.registry,
        &t,
        &world,
        &s6,
        &s7,
    )
    .await;
    h.shutdown().await;
}

/// Property 25, fulfil part, over the extremes and a spread of ids.
#[tokio::test]
async fn property_25_fulfil_refuses_another_entitys_ids() {
    let Some((h, t)) = boot("inv-p25-fulfil").await else {
        return;
    };
    let (world, s6, s7) = s7_world(&h, &t).await;
    let foreign = cases::sales::s6_foreign_setup(&h.registry, &t, &world).await;
    let other = cases::sales::deliveries::s7_foreign_setup(&h.registry, &t, &world, &foreign).await;
    let invoice = cases::sales::deliveries::fulfil::s8_foreign_setup(&h.registry, &t, &world).await;
    let mut ids = vec![Uuid::nil(), Uuid::from_u128(u128::MAX)];
    ids.extend(
        (1u128..=6)
            .map(|i| Uuid::from_u128(i.wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835))),
    );
    for id in ids {
        cases::sales::deliveries::fulfil::p25_fulfil_case(
            &h.registry,
            &t,
            &world,
            &s6,
            &s7,
            &foreign,
            &other,
            &invoice,
            id,
        )
        .await;
    }
    h.shutdown().await;
}

// ---------------------------------------------------------------------------
// slice S10: turnaround
// ---------------------------------------------------------------------------

/// Property 13 over a spread of scenarios: every purchase order lifecycle and
/// unit, every sales order lifecycle and place, the price source and a run of
/// pseudo-random mixes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn property_13_projected_available_and_price_source() {
    let Some((h, t)) = boot("inv-p13").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    for sc in cases::turnaround::P13Scenario::all() {
        cases::turnaround::p13_case(&h.registry, &t, &world, &sc).await;
    }
    h.shutdown().await;
}

/// The last vendor price comes only from orders a person approved.
#[tokio::test]
async fn the_last_price_comes_only_from_approved_orders() {
    let Some((h, t)) = boot("inv-s10-price").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::turnaround::s10_price_comes_only_from_approved_orders(&h.registry, &t, &world).await;
    h.shutdown().await;
}

/// The rule command: validation, versions, replay, clear, the table's guards and
/// a race of two first creates.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replenishment_rules_validate_version_and_replay() {
    let Some((h, t)) = boot("inv-s10-rule").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::turnaround::s10_replenishment_set_validates_versions_and_replays(
        &h.registry,
        &t,
        &world,
    )
    .await;
    h.shutdown().await;
}

/// Property 25, replenishment part, over the extremes and a spread of ids.
#[tokio::test]
async fn property_25_replenishment_refuses_another_entitys_ids() {
    let Some((h, t)) = boot("inv-p25-rule").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    let mut ids = vec![Uuid::nil(), Uuid::from_u128(u128::MAX)];
    ids.extend(
        (1u128..=6)
            .map(|i| Uuid::from_u128(i.wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835))),
    );
    for id in ids {
        cases::turnaround::p25_replenishment_case(&h.registry, &t, &world, id).await;
    }
    h.shutdown().await;
}

/// Turns and days on hand are computed from the movement spine.
#[tokio::test]
async fn turnaround_figures_come_from_the_movement_spine() {
    let Some((h, t)) = boot("inv-s10-turns").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::turnaround::s10_turnaround_figures_come_from_the_movement_spine(
        &h.registry,
        &t,
        &world,
    )
    .await;
    h.shutdown().await;
}

/// Aging assigns the on-hand stock to the newest receipts first.
#[tokio::test]
async fn stock_aging_assigns_the_newest_receipts_first() {
    let Some((h, t)) = boot("inv-s10-aging").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::turnaround::s10_stock_aging_assigns_the_newest_receipts_first(&h.registry, &t, &world)
        .await;
    h.shutdown().await;
}

/// The order cycle counts the delivery that completed each line.
#[tokio::test]
async fn the_order_cycle_counts_the_delivery_that_completed_each_line() {
    let Some((h, t)) = boot("inv-s10-order-cycle").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::turnaround::s10_order_cycle_counts_the_delivery_that_completed_each_line(
        &h.registry,
        &t,
        &world,
    )
    .await;
    h.shutdown().await;
}

/// The purchase cycle counts the receipt that completed each line.
#[tokio::test]
async fn the_purchase_cycle_counts_the_receipt_that_completed_each_line() {
    let Some((h, t)) = boot("inv-s10-po-cycle").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::turnaround::s10_po_cycle_counts_the_receipt_that_completed_each_line(
        &h.registry,
        &t,
        &world,
    )
    .await;
    h.shutdown().await;
}

/// The replenishment migration is idempotent.
#[tokio::test]
async fn replenishment_migration_is_idempotent() {
    let Some((h, t)) = boot("inv-s10-migration").await else {
        return;
    };
    let world = cases::world(&h.registry, &t, true).await;
    cases::turnaround::s10_replenishment_migration_is_idempotent(&h.registry, &t, &world).await;
    h.shutdown().await;
}
