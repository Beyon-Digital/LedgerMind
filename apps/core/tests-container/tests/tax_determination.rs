//! Container-suite proofs for document tax provenance (roadmap Phase 5c,
//! `.kiro/specs/india-tax-determination/`, slice 1). The assertions live in
//! `tests/support/tax_determination_cases.rs` and are shared with
//! `tests/tax_determination_db.rs`, so the same checks run here against a
//! Docker-provisioned PostgreSQL.

mod common;
mod finance_harness;

#[path = "../../tests/support/tax_determination_cases.rs"]
mod cases;

use cases::Tenant;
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
    let tenant = cases::prepare_tenant(&harness.registry, fixture.tenant_id, &fixture.schema).await;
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

container_case!(p1_stamp_fidelity, "taxdet-p1");
container_case!(p2_jurisdiction_width, "taxdet-p2");
container_case!(p3_forward_only_migration, "taxdet-p3");
container_case!(p4_report_reconciles_with_document_tax, "taxdet-p4");
container_case!(p15_exact_money_end_to_end, "taxdet-p15");
container_case!(void_mirror_negates_the_marker, "taxdet-void");
container_case!(copilot_tax_report_tool_nets_credit_notes, "taxdet-tool");
container_case!(report_reads_tax_postings_before_activation, "taxdet-legacy");
container_case!(input_tax_posts_to_the_input_account, "taxdet-input");
container_case!(resolve_read_and_tool_keep_their_shape, "taxdet-resolve");
container_case!(drafts_determine_every_supply_case, "taxdet-supply");
container_case!(choices_overrides_and_refusals, "taxdet-choice");
container_case!(place_of_supply_and_tax_date_paths, "taxdet-place");
container_case!(p14_corrections_mirror_the_original, "taxdet-p14");
container_case!(p20_non_determining_tenants_are_unchanged, "taxdet-p20");
container_case!(p21_derived_drafts_keep_working, "taxdet-p21");
container_case!(quote_conversion_determines_again, "taxdet-quote");
container_case!(
    derived_drafts_of_a_non_determining_tenant_are_unchanged,
    "taxdet-derived"
);
container_case!(
    corrections_keep_the_original_under_determination,
    "taxdet-correct"
);
container_case!(draft_preview_reads_back_what_was_settled, "taxdet-preview");
container_case!(
    p12_issue_recheck_is_fail_closed_leaves_nothing_and_converges,
    "taxdet-p12"
);
container_case!(p13_unresolved_never_posts_or_registers, "taxdet-p13");
container_case!(issue_stamps_freezes_and_checks_choices, "taxdet-issue");
container_case!(acceptance_against_the_bundled_pack, "taxdet-accept");
container_case!(
    an_upgrade_turns_determination_on_and_leaves_history,
    "taxdet-upgrade"
);
container_case!(
    re_enabling_a_registration_keeps_its_pinned_version,
    "taxdet-reenable"
);
container_case!(
    every_other_bundled_pack_chooses_no_rate_and_posts_by_its_roles,
    "taxdet-packs"
);
container_case!(
    a_uk_vat_update_posts_new_bills_to_the_recoverable_account,
    "taxdet-ukvat"
);
container_case!(
    us_sales_tax_offers_no_purchase_codes_and_an_explicit_code_still_posts,
    "taxdet-us"
);
container_case!(
    p3_pinned_registrations_survive_a_new_india_version,
    "taxdet-depth-pin"
);
container_case!(
    the_depth_upgrade_names_its_accounts_and_chooses_reverse_charge,
    "taxdet-depth-up"
);
container_case!(p8_reverse_charge_posting_balances, "taxdet-rcm-p8");
container_case!(
    a_reverse_charge_bill_owes_the_supplier_the_net_only,
    "taxdet-rcm-bill"
);
container_case!(
    a_person_overrides_reverse_charge_with_a_reason,
    "taxdet-rcm-person"
);
container_case!(
    an_older_pack_refuses_a_reverse_charge_answer,
    "taxdet-rcm-older"
);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p16_tenant_isolation() {
    let Some((h, a)) = boot("taxdet-p16a").await else {
        return;
    };
    let fixture = h.pool_tenant("taxdet-p16b").await;
    let b = cases::prepare_tenant(&h.registry, fixture.tenant_id, &fixture.schema).await;
    cases::p16_tenant_isolation(&h.registry, &a, &b).await;
    h.shutdown().await;
}
