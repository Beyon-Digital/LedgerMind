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
