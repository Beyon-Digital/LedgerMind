//! Container-suite proofs for India tax depth (roadmap Phase 5d,
//! `.kiro/specs/india-tax-depth/`). The assertions live in
//! `tests/support/india_tax_depth_cases.rs` and are shared with
//! `tests/india_tax_depth_db.rs`, so the same checks run here against a
//! Docker-provisioned PostgreSQL.

mod common;
mod finance_harness;

#[path = "../../tests/support/india_tax_depth_cases.rs"]
mod cases;

use cases::{prepare_tenant, Tenant};
use core_lib::finance::authorization;
use finance_harness::fixtures::FinanceHarness;
use sea_orm::ConnectionTrait;

fn skip() -> bool {
    common::docker_tests_disabled()
}

async fn boot(label: &str) -> Option<(FinanceHarness, Tenant)> {
    if skip() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return None;
    }
    let harness = FinanceHarness::boot(label).await?;
    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");
    let fixture = harness.pool_tenant(label).await;
    let tenant = prepare_tenant(&harness.registry, fixture.tenant_id, &fixture.schema).await;
    Some((harness, tenant))
}

macro_rules! container_case {
    ($name:ident, $label:literal) => {
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn $name() {
            let Some((h, t)) = boot($label).await else {
                return;
            };
            cases::$name(&h.registry, &t).await;
            h.shutdown().await;
        }
    };
}

container_case!(p5_classification_history_covers_both_writers, "taxdepth-p5");
container_case!(
    classification_refuses_what_it_cannot_stand_behind,
    "taxdepth-hsn-no"
);
container_case!(
    unclassified_items_and_history_read_back,
    "taxdepth-hsn-read"
);
container_case!(tax_that_is_not_a_credit_becomes_cost, "taxdepth-itc");
container_case!(an_older_pack_decides_no_input_credit, "taxdepth-itc-old");
container_case!(p20_gst_facts_are_frozen, "taxdepth-p20");
container_case!(seller_details_and_unit_codes_are_checked, "taxdepth-seller");
container_case!(p11_composition_holds_on_every_date, "taxdepth-p11");
container_case!(a_scheme_change_and_an_issue_never_both_win, "taxdepth-race");
container_case!(
    composition_needs_the_depth_pack_and_its_category,
    "taxdepth-scheme-no"
);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p24_tenant_isolation() {
    let Some((h, a)) = boot("taxdepth-p24a").await else {
        return;
    };
    let fixture = h.pool_tenant("taxdepth-p24b").await;
    let b = prepare_tenant(&h.registry, fixture.tenant_id, &fixture.schema).await;
    cases::p24_tenant_isolation(&h.registry, &a, &b).await;
    h.shutdown().await;
}
