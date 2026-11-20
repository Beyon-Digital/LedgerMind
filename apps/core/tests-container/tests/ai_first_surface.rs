//! Container-suite proofs for Done for you, undo and "Looks right" (roadmap
//! phase 3d, requirements 1.1 to 1.8) and for Needs you, the held-approval guard
//! and the suggestion lifecycle (phase 3e, requirements 2.1 to 2.10), under
//! `.kiro/specs/ai-first-surface/`, and for the AI activity log (phase 3f,
//! requirements 6.1 to 6.6), and for Coming up and the autonomy settings (phase 3g,
//! requirements 4.1 to 4.5 and 5.1 to 5.6).
//!
//! The assertions for the journal path live in
//! `tests/support/ai_first_surface_cases.rs` and are shared with
//! `tests/ai_first_surface_db.rs`, so the same checks run here against a
//! Docker-provisioned PostgreSQL. This suite runs Properties 6, 9, 10, 11, 13,
//! 15, 17, 18, 19, 22, 23 and 24 over the fixed corpus (the container crate has no generator; the
//! proptests run in the local twin). The draft and dispute compensators run here
//! on the full SME fixture, with the real reach tools staged and submitted
//! through the gate under a policy that lets them through on their own.

mod common;
mod finance_harness;

#[path = "../../tests/support/ai_first_surface_cases.rs"]
mod cases;

#[allow(clippy::duplicate_mod)]
#[path = "finance_copilot_support.rs"]
mod sup;

use cases::World;
use core_lib::copilot::conversations::types::RunMode;
use core_lib::finance::authorization::ResolvedExecutionContext;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::copilot::act_gate::{self, ActVerdict, Origin};
use core_lib::finance::copilot::activity::{self, Cursor};
use core_lib::finance::copilot::reach::gate as reach_gate;
use core_lib::finance::copilot::reach::stage::stage;
use core_lib::finance::copilot::reach::tools::{AR_DISPUTE_ITEM, AR_DRAFT_INVOICE};
use core_lib::finance::copilot::reach::ReachBinding;
use core_lib::finance::workflow::types::{NewPolicyRule, NewPolicySet, PolicyEffect};
use finance_harness::fixtures::FinanceHarness;
use sea_orm::{ConnectionTrait, DbBackend, Statement, TransactionTrait};
use serde_json::{json, Value};
use uuid::Uuid;

fn skip() -> bool {
    common::docker_tests_disabled()
}

async fn boot(label: &str) -> Option<(FinanceHarness, World)> {
    if skip() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return None;
    }
    let harness = FinanceHarness::boot(label).await?;
    let fixture = harness.pool_tenant(label).await;
    let world = cases::provision(&harness.registry, fixture.tenant_id, &fixture.schema).await;
    Some((harness, world))
}

/// Properties 6, 9, 10, 11, 13, 15, 17, 18, 19, 22, 23 and 24 over the fixed corpus: every cell the
/// generators are built around, once.
#[tokio::test]
async fn p11_p13_p15_the_corpus_holds_against_real_postgres() {
    let Some((harness, world)) = boot("surface-corpus").await else {
        return;
    };
    let reg = &harness.registry;
    for case in cases::corpus_membership() {
        cases::p11_membership(reg, &world, &case).await;
    }
    for case in cases::corpus_undo() {
        cases::p13_undo_once(reg, &world, &case).await;
    }
    for case in cases::corpus_ack() {
        cases::p15_acknowledge_once(reg, &world, &case).await;
    }
    for case in cases::corpus_held() {
        cases::p9_held_ai_approvals_are_not_approvable(reg, &world, &case).await;
    }
    for case in cases::corpus_suggestions() {
        cases::p10_suggestion_lifecycle(reg, &world, &case).await;
    }
    let fixture = harness.pool_tenant("surface-corpus-other").await;
    let other = cases::provision(reg, fixture.tenant_id, &fixture.schema).await;
    let expected = cases::Expected::default();
    for case in cases::corpus_isolation() {
        cases::p6_needs_you_isolation(reg, [&world, &other], &expected, &case).await;
    }
    let (here, there) = (
        cases::seed_records(reg, &world, "2026-04").await,
        cases::seed_records(reg, &other, "2026-05").await,
    );
    for case in cases::corpus_context() {
        cases::p24_record_context(reg, &world, &here, &there, &case).await;
    }
    for case in cases::corpus_log() {
        cases::p18_activity_entries(reg, &world, &case).await;
    }
    for case in cases::corpus_visibility() {
        cases::p19_visibility(reg, &world, &case).await;
    }
    for case in cases::corpus_presets() {
        cases::p22_preset_application(reg, &world, &case).await;
    }
    for case in cases::corpus_prospective() {
        cases::p23_a_preset_change_is_prospective(reg, &world, &case).await;
    }
    for case in cases::corpus_coming() {
        cases::p17_coming_up_over_the_database(reg, &world, &case).await;
    }
    harness.shutdown().await;
}

/// The examples that are not properties, each on the one tenant.
#[tokio::test]
async fn surface_examples_hold_against_real_postgres() {
    let Some((harness, world)) = boot("surface-examples").await else {
        return;
    };
    let reg = &harness.registry;
    cases::an_ai_action_renders_its_words_and_never_its_rule(reg, &world).await;
    cases::a_service_principal_cannot_undo_or_acknowledge(reg, &world).await;
    cases::a_borrowed_key_changes_nothing(reg, &world).await;
    cases::looks_right_needs_write_authority(reg, &world).await;
    cases::concurrent_undo_takes_effect_once(reg, &world).await;
    cases::what_is_not_done_for_you_is_not_found(reg, &world).await;
    cases::a_failure_between_the_compensator_and_the_follow_up_is_completed_by_a_retry(reg, &world)
        .await;
    cases::the_guard_leaves_ordinary_approvals_alone(reg, &world).await;
    cases::only_a_person_with_copilot_write_can_reject(reg, &world).await;
    cases::a_reject_replays_under_its_key(reg, &world).await;
    cases::racing_accepts_and_rejects_never_split(reg, &world).await;
    cases::a_refused_accept_leaves_the_suggestion_for_the_next_person_who_can(reg, &world).await;
    cases::an_accept_settles_the_suggestion_only_when_the_journal_posted(reg, &world).await;
    cases::reading_needs_you_writes_nothing(reg, &world).await;
    cases::the_autonomy_settings_read_writes_nothing(reg, &world).await;
    cases::a_draft_activated_later_is_attributed_to_who_activated_it(reg, &world).await;
    cases::writers_of_the_default_set_serialise(reg, &world).await;
    cases::coming_up_dates_in_the_workspace_zone(reg, &world).await;
    cases::reading_the_inbox_writes_nothing(reg, &world).await;
    cases::the_seen_cursor_over_the_database(reg, &world).await;
    let fixture = harness.pool_tenant("surface-fresh").await;
    let fresh = cases::provision(reg, fixture.tenant_id, &fixture.schema).await;
    cases::a_first_ai_write_and_a_first_preset_do_not_graft(reg, &fresh).await;
    harness.shutdown().await;
}

/// The roadmap scenario on the journal path (requirement 10.5, interim): a person
/// switches to Routine on its own with a cap; a REST-invoked journal under the cap
/// is allowed on its own and appears in Done for you; one over it is held and
/// appears in Needs you as Reject only, and approving it is refused; Undo
/// reverses the one that posted.
#[tokio::test]
async fn the_routine_scenario_runs_on_the_journal_path() {
    let Some((harness, world)) = boot("surface-routine-scenario").await else {
        return;
    };
    cases::the_routine_scenario_on_the_journal_path(&harness.registry, &world).await;
    harness.shutdown().await;
}

/// An AI call can never undo or acknowledge: both operations are excluded by
/// the gate and never offered to a model, so the refusal comes before any
/// evaluation.
#[tokio::test]
async fn an_ai_call_cannot_undo_or_acknowledge() {
    for op in [
        "agent.activity.undo",
        "agent.activity.acknowledge",
        "agent.suggestion.reject",
        "workflow.policy.apply_preset",
    ] {
        assert!(act_gate::excluded_reason(op).is_some(), "{op}");
        assert!(reach_gate::offered_reason(op).is_some(), "{op}");
    }
}

// ---------------------------------------------------------------------------
// Drafts and disputes: the other two compensators, on the full SME fixture
// ---------------------------------------------------------------------------

const BINDING: ReachBinding = ReachBinding {
    profile_id: "agent.ar_specialist",
    mode: RunMode::Act,
};

/// A set that lets the draft and dispute tools through on their own for the AR
/// specialist up to 1000 USD.
fn allow_ar_writes() -> NewPolicySet {
    NewPolicySet {
        name: "default".into(),
        description: None,
        default_effect: PolicyEffect::RequireApproval,
        rules: vec![NewPolicyRule {
            rule_key: "allow-ar-writes".into(),
            name: "AR drafts and disputes up to 1000 on their own".into(),
            ordinal: 1,
            effect: PolicyEffect::Allow,
            condition: json!([
                {"op": "command_in", "values": [
                    "commercial.document.draft", "receivables.open_item.dispute"
                ]},
                {"op": "amount_lte", "currency": "USD", "value": "1000.0000"},
                {"op": "fact_eq", "path": "agent_profile", "value": "agent.ar_specialist"}
            ]),
            approval_spec: None,
        }],
        activate: true,
    }
}

async fn install(fx: &sup::sme_support::Fx, set: NewPolicySet) {
    let exec = core_lib::finance::workflow::service::upsert_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("policy-{}", Uuid::new_v4()),
        set,
    )
    .await
    .expect("policy set installs");
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = exec;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
}

/// The AI drafts an invoice on its own; returns (approval, header id).
async fn ai_draft(fx: &sup::sme_support::Fx, memo: &str) -> (Uuid, Uuid) {
    let tctx = sup::owner_tctx(fx, sup::OWNER_SCOPES);
    let staged = stage(
        &fx.harness.registry,
        &tctx,
        &BINDING,
        &AR_DRAFT_INVOICE,
        &json!({
            "party_id": fx.customer_id.to_string(),
            "currency": "USD",
            "memo": memo,
            "lines": [{"description": "Consulting", "quantity": "2", "unit_price": "100"}]
        }),
    )
    .await
    .expect("stage");
    let out = act_gate::submit_command(
        &fx.harness.registry,
        &tctx,
        &staged,
        &BINDING,
        None,
        Origin::Rest,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
    let header = out
        .business_ids
        .iter()
        .find(|b| b["kind"] == "COMMERCIAL_DOCUMENT")
        .and_then(|b| b["id"].as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .expect("the draft's header id");
    (out.approval_id.expect("approval"), header)
}

/// The AI disputes the fixture's open invoice on its own.
async fn ai_dispute(fx: &sup::sme_support::Fx) -> Uuid {
    let tctx = sup::owner_tctx(fx, sup::OWNER_SCOPES);
    let staged = stage(
        &fx.harness.registry,
        &tctx,
        &BINDING,
        &AR_DISPUTE_ITEM,
        &json!({"open_item_id": fx.invoice_item.to_string(), "reason": "Customer says the hours are wrong"}),
    )
    .await
    .expect("stage");
    let out = act_gate::submit_command(
        &fx.harness.registry,
        &tctx,
        &staged,
        &BINDING,
        None,
        Origin::Mcp,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
    out.approval_id.expect("approval")
}

async fn listed(fx: &sup::sme_support::Fx, ctx: &ResolvedExecutionContext) -> Vec<Value> {
    let reg = &fx.harness.registry;
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        fx.tenant.schema
    ))
    .await
    .expect("search_path");
    let mut items = Vec::new();
    let mut cursor: Option<Cursor> = None;
    loop {
        let out = activity::done_for_you(&tx, reg, ctx, 50, cursor)
            .await
            .expect("read");
        items.extend(out["items"].as_array().unwrap().iter().cloned());
        match out["next_cursor"].as_str() {
            Some(raw) => cursor = Some(Cursor::parse(raw).expect("cursor")),
            None => break,
        }
    }
    tx.commit().await.expect("commit");
    items
}

fn item_for(items: &[Value], approval: Uuid) -> &Value {
    items
        .iter()
        .find(|i| i["approval_id"] == json!(approval.to_string()))
        .unwrap_or_else(|| panic!("{approval} is not listed"))
}

async fn scalar(fx: &sup::sme_support::Fx, sql: String) -> Option<String> {
    fx.harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(DbBackend::Postgres, sql))
        .await
        .expect("query")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

async fn undo(
    fx: &sup::sme_support::Fx,
    ctx: &ResolvedExecutionContext,
    key: &str,
    approval: Uuid,
) -> Result<Value, core_lib::finance::commands::error::CommandError> {
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) =
        activity::undo(&fx.harness.registry, ctx, key, approval, None).await?;
    Ok(receipt.result.expect("result"))
}

/// A draft the AI made on its own is discarded by Undo, once; a draft a person
/// already discarded reads "Discarded" and Undo only says so.
#[tokio::test]
async fn undoing_a_draft_discards_it_once_and_a_discard_by_hand_reads_discarded() {
    let Some(fx) = sup::sme_support::fixture("surface-draft").await else {
        return;
    };
    sup::activate(&fx).await;
    install(&fx, allow_ar_writes()).await;
    let owner = &fx.owner_ctx;
    let drafts = |memo: &str| {
        format!(
            "SELECT COUNT(*)::text AS v FROM {} WHERE memo = '{memo}'",
            fx.tenant.table("commercial_headers_v2")
        )
    };

    let (approval, header) = ai_draft(&fx, "surface undo me").await;
    assert_eq!(
        scalar(&fx, drafts("surface undo me")).await.as_deref(),
        Some("1")
    );
    let items = listed(&fx, owner).await;
    let item = item_for(&items, approval);
    assert_eq!(item["state"], json!("done"), "{item}");
    assert_eq!(
        item["rule"]["outcome_words"],
        json!("Done on its own"),
        "{item}"
    );
    assert_eq!(
        item["readable"]["headline"]
            .as_str()
            .map(|h| h.starts_with("Draft invoice for ")),
        Some(true),
        "{item}"
    );
    assert_eq!(item["undo"]["available"], json!(true), "{item}");
    assert_eq!(
        item["undo"]["compensator"],
        json!("commercial.document.discard"),
        "{item}"
    );
    assert_eq!(item["undo"]["date_choice"], json!(false), "{item}");
    assert_eq!(
        item["record"],
        json!({"kind": "document", "id": header.to_string()})
    );

    // A date makes no sense for a draft.
    let err = activity::undo(
        &fx.harness.registry,
        owner,
        "draft-date",
        approval,
        Some(cases::date(cases::OPEN_A)),
    )
    .await
    .expect_err("a draft has no date");
    assert_eq!(err.reason(), "date_not_applicable");
    assert_eq!(
        scalar(&fx, drafts("surface undo me")).await.as_deref(),
        Some("1")
    );

    let done = undo(&fx, owner, "draft-undo", approval)
        .await
        .expect("undo");
    assert_eq!(done["already"], json!(false), "{done}");
    assert_eq!(done["state"], json!("undone"), "{done}");
    assert_eq!(done["compensating_record"]["kind"], json!("document"));
    assert_eq!(
        scalar(&fx, drafts("surface undo me")).await.as_deref(),
        Some("0")
    );
    let again = undo(&fx, owner, "draft-undo-2", approval)
        .await
        .expect("already");
    assert_eq!(again["already"], json!(true), "{again}");
    assert_eq!(again["state"], json!("undone"), "{again}");
    let items = listed(&fx, owner).await;
    let item = item_for(&items, approval);
    assert_eq!(item["state"], json!("undone"), "{item}");
    assert_eq!(item["undo"]["available"], json!(false), "{item}");
    assert_eq!(
        item["undone"]["by"]["user_id"],
        json!(owner.principal().id().to_string())
    );

    // A person discards the next one by hand: it reads "Discarded".
    let (second, second_header) = ai_draft(&fx, "surface discarded by hand").await;
    let version: i64 = scalar(
        &fx,
        format!(
            "SELECT row_version::text AS v FROM {} WHERE header_id = '{second_header}'",
            fx.tenant.table("commercial_headers_v2")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    core_lib::finance::commercial::documents::service::discard_document(
        &fx.harness.registry,
        owner,
        "by-hand",
        core_lib::finance::commercial::documents::DiscardSpec {
            header_id: second_header,
            expected_version: version,
        },
    )
    .await
    .expect("a person discards the draft");
    let items = listed(&fx, owner).await;
    let item = item_for(&items, second);
    assert_eq!(item["state"], json!("discarded"), "{item}");
    assert_eq!(item["state_words"], json!("Discarded"));
    let told = undo(&fx, owner, "draft-late", second)
        .await
        .expect("already");
    assert_eq!(told["already"], json!(true), "{told}");
    assert_eq!(told["state"], json!("discarded"), "{told}");
    assert_eq!(
        scalar(
            &fx,
            format!(
                "SELECT COUNT(*)::text AS v FROM {} WHERE approval_id = '{second}'",
                fx.tenant.table("ai_activity_followups")
            )
        )
        .await
        .as_deref(),
        Some("0")
    );
    fx.harness.shutdown().await;
}

/// A dispute the AI raised on its own is resolved by Undo, once, needs
/// `payment:record`, and an item whose dispute someone already resolved reads
/// "Dispute resolved".
#[tokio::test]
async fn undoing_a_dispute_resolves_it_once() {
    let Some(mut fx) = sup::sme_support::fixture("surface-dispute").await else {
        return;
    };
    sup::sme_support::seed_domain(&mut fx).await;
    sup::activate(&fx).await;
    install(&fx, allow_ar_writes()).await;
    let owner = &fx.owner_ctx;
    let state = || {
        scalar(
            &fx,
            format!(
                "SELECT dispute_state AS v FROM {} WHERE open_item_id = '{}'",
                fx.tenant.table("ar_open_items"),
                fx.invoice_item
            ),
        )
    };

    let approval = ai_dispute(&fx).await;
    assert_eq!(state().await.as_deref(), Some("DISPUTED"));
    let items = listed(&fx, owner).await;
    let item = item_for(&items, approval);
    assert_eq!(item["state"], json!("done"), "{item}");
    assert_eq!(
        item["undo"]["compensator"],
        json!("receivables.open_item.resolve_dispute"),
        "{item}"
    );
    assert_eq!(
        item["record"],
        json!({"kind": "open_item", "id": fx.invoice_item.to_string()})
    );
    assert_eq!(item["channel"], json!("MCP"), "{item}");

    // A reader without `payment:record` is told why Undo is not on offer, and
    // the command refuses without touching anything.
    let reader = &fx.readonly_ctx;
    assert!(
        !reader.has_capability("payment:record"),
        "the read-only principal must lack payment:record"
    );
    let seen = listed(&fx, reader).await;
    let seen = item_for(&seen, approval);
    assert_eq!(seen["undo"]["available"], json!(false), "{seen}");
    assert_eq!(
        seen["undo"]["words"],
        json!("Undo needs permission to record payments")
    );
    let err = undo(&fx, reader, "dispute-reader", approval)
        .await
        .expect_err("a reader cannot undo");
    assert_eq!(err.code(), "FORBIDDEN", "{err:?}");
    assert_eq!(state().await.as_deref(), Some("DISPUTED"));

    let done = undo(&fx, owner, "dispute-undo", approval)
        .await
        .expect("undo");
    assert_eq!(done["already"], json!(false), "{done}");
    assert_eq!(done["state"], json!("undone"), "{done}");
    assert_eq!(state().await.as_deref(), Some("RESOLVED"));
    let again = undo(&fx, owner, "dispute-undo-2", approval)
        .await
        .expect("already");
    assert_eq!(again["already"], json!(true), "{again}");
    let items = listed(&fx, owner).await;
    assert_eq!(item_for(&items, approval)["state"], json!("undone"));
    fx.harness.shutdown().await;
}
