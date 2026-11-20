//! Container-suite proofs for inventory and order turnaround (roadmap Phase 6,
//! `.kiro/specs/inventory-orders/`), slice S1: stock setup. The assertions live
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
    harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{owner}','{owner}@inventory.test','!external-auth','','')"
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
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{owner}','{}','COMPANY_OWNER',{scopes})",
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
    let tctx = fixture.ctx(&owner.to_string());
    let ctx = authorization::resolve_rest(
        &harness.registry,
        &tctx,
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("inventory-orders".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner context");
    Tenant {
        schema: fixture.schema.clone(),
        tctx,
        ctx,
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
