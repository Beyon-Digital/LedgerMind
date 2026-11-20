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
