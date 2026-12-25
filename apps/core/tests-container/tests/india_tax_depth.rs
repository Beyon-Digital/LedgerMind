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

container_case!(p5_classification_history_covers_both_writers, "taxdepth-00");
container_case!(
    classification_refuses_what_it_cannot_stand_behind,
    "taxdepth-01"
);
container_case!(unclassified_items_and_history_read_back, "taxdepth-02");
container_case!(p6_ai_classification_never_runs_on_its_own, "taxdepth-03");
container_case!(tax_that_is_not_a_credit_becomes_cost, "taxdepth-04");
container_case!(an_older_pack_decides_no_input_credit, "taxdepth-05");
container_case!(p20_gst_facts_are_frozen, "taxdepth-06");
container_case!(seller_details_and_unit_codes_are_checked, "taxdepth-07");
container_case!(p11_composition_holds_on_every_date, "taxdepth-08");
container_case!(a_scheme_change_and_an_issue_never_both_win, "taxdepth-09");
container_case!(
    composition_needs_the_depth_pack_and_its_category,
    "taxdepth-10"
);
container_case!(
    p13_withholding_registrations_create_no_tax_codes,
    "taxdepth-11"
);
container_case!(
    a_party_withholding_profile_is_kept_by_revision,
    "taxdepth-12"
);
container_case!(p15_bill_withholding_keeps_the_ledgers_equal, "taxdepth-13");
container_case!(p16_replay_withholds_once, "taxdepth-14");
container_case!(thresholds_catch_up_and_certificates, "taxdepth-15");
container_case!(an_assistant_names_a_bills_section, "taxdepth-16");
container_case!(p17_customer_tds_on_receipts_balances, "taxdepth-17");
container_case!(p18_no_base_is_withheld_twice, "taxdepth-18");
container_case!(an_advances_tax_moves_to_the_bill, "taxdepth-19");
container_case!(p19_tcs_raises_what_the_customer_owes, "taxdepth-20");
container_case!(p28_the_customer_is_asked_for_what_is_due, "taxdepth-21");
container_case!(p27_exports_are_deterministic, "taxdepth-22");
container_case!(exports_say_what_is_missing, "taxdepth-23");
container_case!(a_cancelled_document_is_not_exported, "taxdepth-24");
container_case!(expense_credit_p1_preview_equals_posting, "taxdepth-25");
container_case!(an_expense_says_what_was_bought, "taxdepth-26");
container_case!(a_bank_line_says_what_was_bought, "taxdepth-27");
container_case!(a_vendor_advance_previews_what_it_withholds, "taxdepth-28");
container_case!(a_tan_is_never_printed, "taxdepth-29");
container_case!(expense_credit_p3_a_claims_line_is_a_bills_line, "taxdepth-30");
container_case!(a_claim_line_says_what_was_bought, "taxdepth-31");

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
