//! Container-suite proofs for India GST returns
//! (`.kiro/specs/india-gst-returns/`). The assertions live in
//! `tests/support/india_gst_returns_cases.rs` and are shared with
//! `tests/india_gst_returns_db.rs`, so the same checks run here against a
//! Docker-provisioned PostgreSQL.

mod common;
mod finance_harness;

#[path = "../../tests/support/india_gst_returns_cases.rs"]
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

container_case!(
    preferences_drive_each_registrations_calendar,
    "gstreturns-00"
);
container_case!(p13_history_is_append_only, "gstreturns-01");
container_case!(previews_follow_issued_documents, "gstreturns-02");
container_case!(p4_the_ledger_tie_out_is_exact, "gstreturns-03");
container_case!(versions_follow_the_books, "gstreturns-04");
container_case!(purchases_meet_the_portals_statement, "gstreturns-05");
container_case!(liability_uses_the_recorded_balance, "gstreturns-06");
container_case!(files_follow_an_accepted_version, "gstreturns-07");
container_case!(p12_filing_is_a_persons_direct_act, "gstreturns-08");
container_case!(a_cancelled_bills_credit_comes_back_in_the_next_return, "gstreturns-09");
container_case!(p21_corrections_flow_forward, "gstreturns-10");
container_case!(a_settlement_clears_the_tax_and_carries_the_credit, "gstreturns-11");
container_case!(several_gstins_stay_apart, "gstreturns-12");
container_case!(late_credit_is_claimed_once, "gstreturns-13");
container_case!(p22_the_operator_prepares_under_the_policy, "gstreturns-14");
container_case!(a_claims_credit_is_claimed_like_a_bills, "gstreturns-15");

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p15_tenant_isolation() {
    let Some((h, a)) = boot("gstreturns-p15a").await else {
        return;
    };
    let fixture = h.pool_tenant("gstreturns-p15b").await;
    let b = prepare_tenant(&h.registry, fixture.tenant_id, &fixture.schema).await;
    cases::p15_tenant_isolation(&h.registry, &a, &b).await;
    h.shutdown().await;
}
