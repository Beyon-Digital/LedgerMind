//! Container-suite proofs for journal reversal (roadmap phase 3c,
//! requirement 1.4, `.kiro/specs/ai-first-surface/`). The assertions live in
//! `tests/support/journal_reverse_cases.rs` and are shared with
//! `tests/journal_reverse_db.rs`, so the same checks run here against a
//! Docker-provisioned PostgreSQL. This suite runs Property 12 over the fixed
//! corpus (the container crate has no generator); the proptest runs in the
//! local twin.

mod common;
mod finance_harness;

#[path = "../../tests/support/journal_reverse_cases.rs"]
mod cases;

use cases::Env;
use finance_harness::fixtures::FinanceHarness;

fn skip() -> bool {
    common::docker_tests_disabled()
}

async fn boot(label: &str) -> Option<(FinanceHarness, Env)> {
    if skip() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return None;
    }
    let harness = FinanceHarness::boot(label).await?;
    let fixture = harness.pool_tenant(label).await;
    let env = cases::provision_env(&harness.registry, fixture.tenant_id, &fixture.schema).await;
    Some((harness, env))
}

/// Property 12 over the fixed corpus: every cell of the case space once.
#[tokio::test]
async fn p12_the_corpus_reverses_or_refuses_as_the_rules_say() {
    let Some((harness, env)) = boot("reverse-corpus").await else {
        return;
    };
    for case in cases::corpus() {
        cases::run_case(&harness.registry, &env, &case).await;
    }
    harness.shutdown().await;
}

/// The examples that are not properties, each on the one tenant.
#[tokio::test]
async fn reversal_examples_hold_against_real_postgres() {
    let Some((harness, env)) = boot("reverse-examples").await else {
        return;
    };
    let reg = &harness.registry;
    cases::the_index_is_unique_and_partial_and_refuses_a_second_reversal_row(reg, &env).await;
    cases::two_concurrent_reversals_commit_exactly_one(reg, &env).await;
    cases::a_member_without_journal_adjust_is_refused(reg, &env).await;
    cases::a_service_principal_is_refused(reg, &env).await;
    cases::a_journal_a_module_posted_is_refused(reg, &env).await;
    cases::unknown_journals_and_changed_requests_are_refused(reg, &env).await;
    cases::a_refused_date_can_be_retried_with_a_new_key(reg, &env).await;
    cases::post_and_reversal_leave_every_account_at_zero(reg, &env).await;
    harness.shutdown().await;
}
