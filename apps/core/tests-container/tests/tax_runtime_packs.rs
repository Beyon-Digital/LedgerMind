//! Container-suite proofs for runtime tax packs (roadmap Phase 5a + 5b).
//!
//! The assertions live in `tests/support/tax_runtime_cases.rs` and are shared
//! with `tests/tax_runtime_packs_db.rs`, so the same checks run here against a
//! Docker-provisioned PostgreSQL. The headline acceptance case is
//! `p5_p7_new_country_pack_registers_activates_enables_and_calculates`: a new
//! country's VAT pack is registered, reviewed and activated through the public
//! extension commands, enabled as a registration, and used to calculate exact
//! tax with no code change.

mod common;
mod finance_harness;

#[path = "../../tests/support/tax_runtime_cases.rs"]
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
             VALUES ('{owner}','{owner}@tax.test','!external-auth','','')"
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
            correlation_id: Some("tax-packs".into()),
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

async fn boot(label: &str, tenants: usize) -> Option<(FinanceHarness, Vec<Tenant>)> {
    if skip() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return None;
    }
    let harness = FinanceHarness::boot(label).await?;
    let mut out = Vec::new();
    for i in 0..tenants {
        out.push(tenant(&harness, &format!("{label}-{i}")).await);
    }
    Some((harness, out))
}

#[tokio::test]
async fn p4_bundled_packs_install_once_through_the_registry() {
    let Some((h, t)) = boot("taxrt-p4", 1).await else {
        return;
    };
    cases::p4_bundled_packs_install_once_through_the_registry(&h.registry, &t).await;
    h.shutdown().await;
}

#[tokio::test]
async fn p5_p7_new_country_pack_registers_activates_enables_and_calculates() {
    let Some((h, t)) = boot("taxrt-p7", 1).await else {
        return;
    };
    cases::p5_p7_new_country_pack_registers_activates_enables_and_calculates(&h.registry, &t).await;
    h.shutdown().await;
}

#[tokio::test]
async fn p8_profile_save_is_atomic_replay_safe_and_idempotent_per_plugin() {
    let Some((h, t)) = boot("taxrt-p8", 1).await else {
        return;
    };
    cases::p8_profile_save_is_atomic_replay_safe_and_idempotent_per_plugin(&h.registry, &t).await;
    h.shutdown().await;
}

#[tokio::test]
async fn p9_disable_reenable_and_upgrade_keep_history() {
    let Some((h, t)) = boot("taxrt-p9", 1).await else {
        return;
    };
    cases::p9_disable_reenable_and_upgrade_keep_history(&h.registry, &t).await;
    h.shutdown().await;
}

#[tokio::test]
async fn p10_a_pack_registered_in_one_tenant_is_invisible_in_another() {
    let Some((h, t)) = boot("taxrt-p10", 2).await else {
        return;
    };
    cases::p10_a_pack_registered_in_one_tenant_is_invisible_in_another(&h.registry, &t).await;
    h.shutdown().await;
}
