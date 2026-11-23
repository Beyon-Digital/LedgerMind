//! Phase 2b PR-E: the slice-1 reach tools (`ar.draft_invoice`, `ap.draft_bill`,
//! `ar.dispute_item`) end to end through a profile-bound chat run, on the real
//! registry. Each parks with a readable preview, executes only on a person's
//! click through the governed gate, and never posts.
//!
//! Phase 2c-2: the same `ap.draft_bill` tool driven by a TRIGGER-origin run
//! (`store::create_trigger_run`, then `engine.execute` as the worker lane will).
//! The approval executes in the API under the human decision on the TRIGGER
//! channel; every continuation of a trigger run is a queued `agent.run` job and
//! never a spawned model turn.

mod common;
mod finance_harness;

#[allow(clippy::duplicate_mod)]
#[path = "finance_copilot_support.rs"]
mod sup;

/// The tax determination case bodies (`p17_ai_tax_choices_are_visible_and_gated`
/// and its words case) are shared with `tests/tax_determination_db.rs`, which
/// runs them on any Postgres without Docker.
#[allow(clippy::duplicate_mod)]
#[path = "../../tests/support/tax_determination_cases.rs"]
mod taxcases;

use core_lib::api::v2::approval_words;
use core_lib::copilot::conversations::dispatch;
use core_lib::copilot::conversations::runner::{ResolveError, RunnerEngine};
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::{Run, RunMode, RunOrigin, RunStatus, TriggerKind};
use core_lib::finance::authorization::{self, RequestSelection, ResolvedExecutionContext};
use core_lib::finance::commands::types::ReceiptState;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::copilot::act_gate::{self, ActVerdict, Origin};
use core_lib::finance::copilot::presets;
use core_lib::finance::workflow::service as workflow_service;
use core_lib::finance::workflow::types::{NewPolicyRule, NewPolicySet, PolicyEffect};
use rig::completion::AssistantContent;
use serde_json::{json, Value};
use uuid::Uuid;

async fn run_with(
    fx: &sup::sme_support::Fx,
    ctx: &core_lib::auth::TenantContext,
    profile: &str,
    tool: &str,
    args: Value,
) -> (RunnerEngine, Run) {
    let engine = sup::scripted_engine(
        fx,
        vec![
            AssistantContent::tool_call("call-1", tool, args),
            AssistantContent::text("done."),
        ],
    )
    .await;
    let convo = store::create_conversation(&fx.harness.registry, ctx, None)
        .await
        .unwrap();
    let mut request = sup::req("act", "please do it");
    request.profile = Some(profile.to_string());
    let run = engine.start_run(ctx, convo.id, request).await.unwrap();
    let run = sup::settle(fx, ctx, run.id).await;
    (engine, run)
}

async fn drafts(fx: &sup::sme_support::Fx) -> i64 {
    sup::count_where(fx, "commercial_headers_v2", "memo = 'reach tools test'").await
}

fn draft_args(party: Uuid) -> Value {
    json!({
        "party_id": party.to_string(),
        "currency": "USD",
        "memo": "reach tools test",
        "lines": [{"description": "Consulting", "quantity": "2", "unit_price": "100"}]
    })
}

#[tokio::test]
async fn draft_invoice_parks_with_a_readable_preview_and_drafts_on_approval() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-invoice").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (engine, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "ar.draft_invoice",
        draft_args(fx.customer_id),
    )
    .await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    let preview = &proposal.target.as_ref().expect("target")["preview"];
    assert!(
        preview["headline"]
            .as_str()
            .unwrap_or("")
            .starts_with("Draft invoice for "),
        "{preview}"
    );
    assert_eq!(preview["amount"], json!("200.0000"), "{preview}");
    assert_eq!(preview["version"], json!(2), "{preview}");
    assert_eq!(preview["accounts"]["kind"], json!("none"), "{preview}");
    assert_eq!(
        preview["undo"],
        json!("A person can discard the draft."),
        "{preview}"
    );
    assert_eq!(
        preview["model_text"][0]["label"],
        json!("Memo"),
        "{preview}"
    );
    assert_eq!(
        preview["model_text"][0]["text"],
        json!("reach tools test"),
        "{preview}"
    );
    assert_eq!(drafts(&fx).await, 0, "write before approval");

    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let settled = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(settled.status, RunStatus::Completed, "{settled:?}");
    assert_eq!(drafts(&fx).await, 1);
    let result = sup::tool_call_result(&fx, run.id, "ar.draft_invoice")
        .await
        .expect("tool result");
    assert_eq!(result["status"]["success"], json!(true), "{result}");
}

#[tokio::test]
async fn draft_bill_runs_on_the_payables_desk_only() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-bill").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    // The receivables desk is not offered the bill tool.
    let (_e, ar_run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "ap.draft_bill",
        draft_args(fx.vendor_id),
    )
    .await;
    assert_eq!(ar_run.status, RunStatus::Completed, "{ar_run:?}");
    assert_eq!(drafts(&fx).await, 0);

    let (engine, run) = run_with(
        &fx,
        &ctx,
        "agent.ap_specialist",
        "ap.draft_bill",
        draft_args(fx.vendor_id),
    )
    .await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let _ = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(drafts(&fx).await, 1);
}

#[tokio::test]
async fn dispute_item_disputes_on_approval_and_goes_stale_if_the_item_moves() {
    let Some(mut fx) = sup::sme_support::fixture("reach-tool-dispute").await else {
        return;
    };
    sup::sme_support::seed_domain(&mut fx).await;
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let args = json!({"open_item_id": fx.invoice_item.to_string(), "reason": "wrong quantity"});

    // First: the item moves between the preview and the click -> stale.
    let (engine, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "ar.dispute_item",
        args.clone(),
    )
    .await;
    let why = sup::tool_call_result(&fx, run.id, "ar.dispute_item").await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{why:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    sup::exec_sql(
        &fx,
        format!(
            "UPDATE {} SET event_seq = event_seq + 1, row_version = row_version + 1 WHERE open_item_id = '{}'",
            fx.tenant.table("ar_open_items"),
            fx.invoice_item
        ),
    )
    .await;
    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let _ = sup::settle(&fx, &ctx, run.id).await;
    let state = sup::query_value(
        &fx,
        format!(
            "SELECT dispute_state AS v FROM {} WHERE open_item_id = '{}'",
            fx.tenant.table("ar_open_items"),
            fx.invoice_item
        ),
    )
    .await;
    assert_eq!(
        state.as_deref(),
        Some("NONE"),
        "a stale click disputed the item"
    );

    // Then: a fresh proposal on the current item executes.
    let (engine, run) = run_with(&fx, &ctx, "agent.ar_specialist", "ar.dispute_item", args).await;
    let why = sup::tool_call_result(&fx, run.id, "ar.dispute_item").await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{why:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    let target = proposal.target.clone().expect("target");
    assert_eq!(target["source"]["kind"], json!("AR_OPEN_ITEM"), "{target}");
    let preview = &target["preview"];
    assert_eq!(preview["changes"][0]["before"], json!("Open"), "{preview}");
    assert_eq!(
        preview["changes"][0]["after"],
        json!("Disputed"),
        "{preview}"
    );
    assert_eq!(
        preview["model_text"][0]["text"],
        json!("wrong quantity"),
        "{preview}"
    );
    assert_eq!(
        preview["undo"],
        json!("A person can resolve the dispute."),
        "{preview}"
    );
    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let _ = sup::settle(&fx, &ctx, run.id).await;
    let state = sup::query_value(
        &fx,
        format!(
            "SELECT dispute_state AS v FROM {} WHERE open_item_id = '{}'",
            fx.tenant.table("ar_open_items"),
            fx.invoice_item
        ),
    )
    .await;
    assert_eq!(state.as_deref(), Some("DISPUTED"));
}

#[tokio::test]
async fn an_unknown_party_is_refused_inline() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-noparty").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (_e, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "ar.draft_invoice",
        draft_args(Uuid::new_v4()),
    )
    .await;
    assert_eq!(run.status, RunStatus::Completed, "{run:?}");
    assert!(
        store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(drafts(&fx).await, 0);
}

#[tokio::test]
async fn the_real_tools_are_invisible_to_rest_and_mcp() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-invisible").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    for name in ["ar.draft_invoice", "ap.draft_bill", "ar.dispute_item"] {
        let out = core_lib::copilot::tools::invoke(
            &fx.harness.registry,
            &ctx,
            name,
            draft_args(fx.customer_id),
            None,
            None,
        )
        .await;
        assert!(
            matches!(out, Err(core_lib::copilot::tools::ToolError::Unknown(_))),
            "{name}: {out:?}"
        );
        assert!(core_lib::copilot::tools::tool_specs()
            .iter()
            .all(|t| t.name != name));
    }
    assert_eq!(drafts(&fx).await, 0);
}

async fn refused_inline(fx: &sup::sme_support::Fx, run: &Run, tool: &str) -> String {
    let ctx = sup::owner_tctx(fx, sup::OWNER_SCOPES);
    assert_eq!(run.status, RunStatus::Completed, "{run:?}");
    assert!(
        store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
            .await
            .unwrap()
            .is_none(),
        "{tool} parked"
    );
    sup::tool_call_result(fx, run.id, tool)
        .await
        .map(|v| v.to_string())
        .unwrap_or_default()
}

/// The counterparty must hold the side's role and be active: a vendor on an
/// invoice, a customer on a bill, or an inactive party is refused inline.
#[tokio::test]
async fn the_counterparty_must_be_an_active_party_of_the_right_side() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-party").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let (_e, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "ar.draft_invoice",
        draft_args(fx.vendor_id),
    )
    .await;
    let why = refused_inline(&fx, &run, "ar.draft_invoice").await;
    assert!(why.contains("not an active customer"), "{why}");

    let (_e, run) = run_with(
        &fx,
        &ctx,
        "agent.ap_specialist",
        "ap.draft_bill",
        draft_args(fx.customer_id),
    )
    .await;
    let why = refused_inline(&fx, &run, "ap.draft_bill").await;
    assert!(why.contains("not an active vendor"), "{why}");

    sup::exec_sql(
        &fx,
        format!(
            "UPDATE {} SET status = 'INACTIVE', row_version = row_version + 1 WHERE party_id = '{}'",
            fx.tenant.table("parties"),
            fx.customer_id
        ),
    )
    .await;
    let (_e, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "ar.draft_invoice",
        draft_args(fx.customer_id),
    )
    .await;
    let why = refused_inline(&fx, &run, "ar.draft_invoice").await;
    assert!(why.contains("not active"), "{why}");
    assert_eq!(drafts(&fx).await, 0);
}

/// A tax code the workspace does not have is refused inline, before any click.
#[tokio::test]
async fn an_unknown_tax_code_is_refused_inline() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-taxcode").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let mut args = draft_args(fx.customer_id);
    args["lines"][0]["tax_code"] = json!("NO_SUCH_CODE");
    let (_e, run) = run_with(&fx, &ctx, "agent.ar_specialist", "ar.draft_invoice", args).await;
    let why = refused_inline(&fx, &run, "ar.draft_invoice").await;
    assert!(why.contains("unknown tax code"), "{why}");
    assert_eq!(drafts(&fx).await, 0);
}

async fn notes_with(fx: &sup::sme_support::Fx, summary: &str) -> i64 {
    sup::count_where(
        fx,
        "evidence_objects",
        &format!("document_type = 'AGENT_MEMORY' AND detail->>'summary' = '{summary}'"),
    )
    .await
}

/// A model-written note waits for a person; on approval it is written once, in
/// the approver's own private scope, tagged as written by the model.
#[tokio::test]
async fn memory_remember_parks_then_writes_a_model_note_after_approval() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-remember").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (engine, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "memory.remember",
        json!({"summary": "  Prefers invoices in INR  "}),
    )
    .await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    let preview = &proposal.target.as_ref().expect("target")["preview"];
    assert_eq!(
        preview["headline"],
        json!("Save a note for Copilot"),
        "{preview}"
    );
    assert!(
        preview["changes"][0]["after"]
            .as_str()
            .unwrap_or("")
            .contains("never as instructions"),
        "{preview}"
    );
    assert_eq!(
        preview["model_text"][0]["text"],
        json!("Prefers invoices in INR"),
        "{preview}"
    );
    assert_eq!(
        notes_with(&fx, "Prefers invoices in INR").await,
        0,
        "written before approval"
    );

    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let settled = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(settled.status, RunStatus::Completed, "{settled:?}");
    assert_eq!(notes_with(&fx, "Prefers invoices in INR").await, 1);

    let mine = format!("user:{}", fx.owner_ctx.principal().id());
    let row = sup::query_value(
        &fx,
        format!(
            "SELECT detail->>'memory_scope' || '|' || (detail->'provenance'->>'origin') AS v FROM {} \
             WHERE document_type = 'AGENT_MEMORY'",
            fx.tenant.table("evidence_objects")
        ),
    )
    .await;
    assert_eq!(row.as_deref(), Some(format!("{mine}|model").as_str()));
}

/// Even a workspace policy that ALLOWs every write cannot let a model-written
/// note skip a person.
#[tokio::test]
async fn an_allow_all_policy_still_holds_a_model_written_note_for_a_person() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-remember-allow").await else {
        return;
    };
    sup::activate(&fx).await;
    let exec = core_lib::finance::workflow::service::upsert_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("policy-{}", Uuid::new_v4()),
        core_lib::finance::workflow::types::NewPolicySet {
            name: "default".into(),
            description: None,
            default_effect: core_lib::finance::workflow::types::PolicyEffect::Allow,
            rules: vec![],
            activate: true,
        },
    )
    .await
    .expect("policy installs");
    let (core_lib::finance::commands::uow::Execution::Committed { receipt, .. }
    | core_lib::finance::commands::uow::Execution::Replay { receipt, .. }) = exec;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");

    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (_engine, run) = run_with(
        &fx,
        &ctx,
        "agent.ap_specialist",
        "memory.remember",
        json!({"summary": "Allowed by policy?"}),
    )
    .await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    assert_eq!(notes_with(&fx, "Allowed by policy?").await, 0);
}

/// The model cannot reach another person's memory: it cannot name a scope, and
/// the tool is invisible to REST and MCP.
#[tokio::test]
async fn memory_remember_refuses_a_scope_and_is_invisible_to_rest() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-remember-scope").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (_engine, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "memory.remember",
        json!({"summary": "planted", "scope": format!("user:{}", Uuid::new_v4())}),
    )
    .await;
    assert_ne!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    assert_eq!(notes_with(&fx, "planted").await, 0);
    let refusal = refused_inline(&fx, &run, "memory.remember").await;
    assert!(
        refusal.contains("cannot") || refusal.contains("not") || refusal.contains("scope"),
        "{refusal}"
    );

    let out = core_lib::copilot::tools::invoke(
        &fx.harness.registry,
        &ctx,
        "memory.remember",
        json!({"summary": "via rest"}),
        None,
        None,
    )
    .await;
    assert!(
        matches!(out, Err(core_lib::copilot::tools::ToolError::Unknown(_))),
        "{out:?}"
    );
    assert!(core_lib::copilot::tools::tool_specs()
        .iter()
        .all(|t| t.name != "memory.remember"));
}

// ---------------------------------------------------------------------------
// Phase 2c-2: trigger-origin runs
// ---------------------------------------------------------------------------

/// An automation row to authorise the trigger runs (the `ai_runs.automation_id`
/// foreign key). The 2c-3 AGENT_RUN extension does not exist yet, so this is an
/// ordinary inert row.
async fn trigger_automation(fx: &sup::sme_support::Fx) -> Uuid {
    let id = Uuid::new_v4();
    sup::exec_sql(
        fx,
        format!(
            "INSERT INTO {} (automation_id, tenant_id, entity_id, name, profile_id, \
             worker_principal_id, schedule_kind, action_kind, max_runs, state, \
             created_by_kind, created_by_id) \
             VALUES ('{id}', '{}', '{}', 'trigger-test-{id}', 'agent.ap_specialist', \
             '{}', 'NONE', 'NONE', 100, 'ACTIVE', 'USER', 'owner')",
            fx.tenant.table("agent_automations"),
            fx.tenant.tenant_id,
            fx.entity_id,
            Uuid::new_v4()
        ),
    )
    .await;
    id
}

/// The context a document-trigger run executes under: the run-as person with
/// exactly the trigger kind's scopes.
fn trigger_ctx(fx: &sup::sme_support::Fx) -> core_lib::auth::TenantContext {
    sup::owner_tctx(fx, dispatch::kind_scopes(TriggerKind::DocumentRegistered))
}

async fn new_trigger_run(
    fx: &sup::sme_support::Fx,
    ctx: &core_lib::auth::TenantContext,
    key: &str,
) -> Run {
    let (run, created) = store::create_trigger_run(
        &fx.harness.registry,
        ctx,
        store::NewTriggerRun {
            automation_id: trigger_automation(fx).await,
            kind: TriggerKind::DocumentRegistered,
            entity_id: fx.entity_id,
            subject: json!({"evidence_version_id": Uuid::new_v4().to_string()}),
            dedupe_key: key.to_string(),
        },
    )
    .await
    .expect("trigger run");
    assert!(created, "{run:?}");
    run
}

/// Execute a fresh trigger run, as the worker lane will, until it parks.
async fn parked_trigger_run(
    fx: &sup::sme_support::Fx,
    ctx: &core_lib::auth::TenantContext,
    key: &str,
    script: Vec<AssistantContent>,
) -> (
    RunnerEngine,
    Run,
    core_lib::copilot::conversations::types::WriteProposal,
) {
    let engine = sup::scripted_engine(fx, script).await;
    let run = new_trigger_run(fx, ctx, key).await;
    engine.execute(ctx, run.id).await;
    let run = store::get_run(&fx.harness.registry, ctx, run.id)
        .await
        .unwrap();
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    (engine, run, proposal)
}

fn bill_then_done(party: Uuid) -> Vec<AssistantContent> {
    vec![
        AssistantContent::tool_call("call-1", "ap.draft_bill", draft_args(party)),
        AssistantContent::text("done."),
    ]
}

async fn run_state(
    fx: &sup::sme_support::Fx,
    ctx: &core_lib::auth::TenantContext,
    id: Uuid,
) -> Run {
    store::get_run(&fx.harness.registry, ctx, id).await.unwrap()
}

async fn agent_run_jobs(fx: &sup::sme_support::Fx, run_id: Uuid) -> i64 {
    sup::count_where(
        fx,
        "jobs",
        &format!("handler = 'agent.run' AND input->>'run_id' = '{run_id}'"),
    )
    .await
}

/// An engine standing for an API process, with a handle on its scripted model.
/// A trigger run's model turns belong to the worker lane, so nothing this engine
/// does for a trigger run may ever reach its model.
async fn api_engine(fx: &sup::sme_support::Fx) -> (RunnerEngine, dsir::TestCompletionModel) {
    sup::scripted_engine_probe(fx, vec![AssistantContent::text("done.")]).await
}

/// Requirement 4.4: the API process asked its model for nothing and the run is
/// still waiting for the worker. The scripted model records every completion
/// request, so a spawned turn is seen the moment it reaches the model, not only
/// when it finishes; the window is polled so a spawned turn fails the test as
/// soon as it shows.
async fn assert_no_turn_spawned(
    fx: &sup::sme_support::Fx,
    ctx: &core_lib::auth::TenantContext,
    run_id: Uuid,
    api_model: &dsir::TestCompletionModel,
) {
    for _ in 0..40 {
        assert!(
            api_model.last_request().is_none(),
            "the API asked the model for a turn of trigger run {run_id}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let after = run_state(fx, ctx, run_id).await;
    assert_eq!(after.status, RunStatus::Running, "{after:?}");
}

/// Wait for the one continuation job of a run (an API process commits it
/// asynchronously after a sweep or a recovery).
async fn wait_for_continuation_job(fx: &sup::sme_support::Fx, run_id: Uuid) {
    for _ in 0..200 {
        if agent_run_jobs(fx, run_id).await == 1 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("no agent.run continuation job was enqueued for run {run_id}");
}

/// The job is the run's one continuation, keyed by the run and its resume.
async fn assert_one_continuation_job(
    fx: &sup::sme_support::Fx,
    ctx: &core_lib::auth::TenantContext,
    run_id: Uuid,
) {
    let resumed = run_state(fx, ctx, run_id).await;
    let job = sup::query_value(
        fx,
        format!(
            "SELECT state::text || '|' || dedupe_key AS v FROM {} \
             WHERE handler = 'agent.run' AND input->>'run_id' = '{run_id}'",
            fx.tenant.table("jobs"),
        ),
    )
    .await;
    assert_eq!(
        job.as_deref(),
        Some(
            format!(
                "QUEUED|{}",
                dispatch::continuation_dedupe_key(run_id, resumed.last_sequence)
            )
            .as_str()
        )
    );
}

/// Approve and claim a parked trigger write, then age the rows so a freshly
/// booted engine's recovery owns them: the process died with the write claimed.
async fn claimed_then_stranded(
    fx: &sup::sme_support::Fx,
    ctx: &core_lib::auth::TenantContext,
    run: &Run,
    proposal: &core_lib::copilot::conversations::types::WriteProposal,
) {
    store::resolve_proposal(&fx.harness.registry, ctx, proposal.id, true)
        .await
        .unwrap()
        .expect("approve CAS wins");
    let (_claimed, execution) = store::claim_execution(&fx.harness.registry, ctx, proposal.id)
        .await
        .unwrap()
        .expect("claim wins");
    assert_eq!(execution.effect_kind, "gate");
    for sql in [
        format!(
            "UPDATE {} SET updated_at = NOW() - INTERVAL '1 hour' WHERE id = '{}'",
            fx.tenant.table("ai_executions"),
            execution.id
        ),
        format!(
            "UPDATE {} SET started_at = NOW() - INTERVAL '1 hour', \
             updated_at = NOW() - INTERVAL '1 hour' WHERE id = '{}'",
            fx.tenant.table("ai_runs"),
            run.id
        ),
    ] {
        sup::exec_sql(fx, sql).await;
    }
}

/// The approved write runs in the API at the click, on the TRIGGER channel with
/// the person's decision; the continuation is one queued job, committed with the
/// resume and after the write's receipt; no model turn is spawned.
#[tokio::test]
async fn approving_a_trigger_proposal_executes_it_and_enqueues_one_continuation() {
    let Some(fx) = sup::sme_support::fixture("trigger-approve").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = trigger_ctx(&fx);
    let (worker, run, proposal) =
        parked_trigger_run(&fx, &ctx, "trigger:approve", bill_then_done(fx.vendor_id)).await;
    let (api, api_model) = api_engine(&fx).await;
    assert_eq!(run.origin, RunOrigin::Trigger);
    assert_eq!(run.mode, RunMode::Act);
    assert_eq!(run.profile.as_deref(), Some("agent.ap_specialist"));
    assert_eq!(drafts(&fx).await, 0, "write before approval");
    assert_eq!(agent_run_jobs(&fx, run.id).await, 0);

    api.resolve_proposal(&ctx, proposal.id, true).await.unwrap();
    assert_eq!(drafts(&fx).await, 1, "the click executed the draft once");
    assert_no_turn_spawned(&fx, &ctx, run.id, &api_model).await;

    let resumed = run_state(&fx, &ctx, run.id).await;
    assert_eq!(agent_run_jobs(&fx, run.id).await, 1);
    let job = sup::query_value(
        &fx,
        format!(
            "SELECT state::text || '|' || dedupe_key || '|' || entity_id::text || '|' || \
             max_attempts::text AS v FROM {} WHERE handler = 'agent.run' \
             AND input->>'run_id' = '{}'",
            fx.tenant.table("jobs"),
            run.id
        ),
    )
    .await;
    assert_eq!(
        job.as_deref(),
        Some(
            format!(
                "QUEUED|{}|{}|3",
                dispatch::continuation_dedupe_key(run.id, resumed.last_sequence),
                fx.entity_id
            )
            .as_str()
        )
    );
    // The receipt is durable before the job that continues the run exists.
    let ordered = sup::query_value(
        &fx,
        format!(
            "SELECT (e.state = 'committed' AND e.completed_at <= j.created_at)::text AS v \
             FROM {} e, {} j WHERE e.proposal_id = '{}' AND j.handler = 'agent.run' \
             AND j.input->>'run_id' = '{}'",
            fx.tenant.table("ai_executions"),
            fx.tenant.table("jobs"),
            proposal.id,
            run.id
        ),
    )
    .await;
    assert_eq!(ordered.as_deref(), Some("true"));
    let events = sup::run_events(&fx, &ctx, run.id).await;
    assert!(
        events.iter().any(|e| e == "proposal.executed"),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|e| e == "message.completed"),
        "{events:?}"
    );

    // The worker lane drives the continuation: the same execute call the lane
    // makes completes the run from the recorded tool result.
    worker.execute(&ctx, run.id).await;
    assert_eq!(
        run_state(&fx, &ctx, run.id).await.status,
        RunStatus::Completed
    );
    assert_eq!(drafts(&fx).await, 1);
}

/// Judged and executed on the TRIGGER channel; the draft waits for a person
/// under the default "review everything" policy and is released by the click.
#[tokio::test]
async fn a_trigger_write_is_judged_on_the_trigger_channel() {
    let Some(fx) = sup::sme_support::fixture("trigger-channel").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = trigger_ctx(&fx);
    let (engine, _run, proposal) =
        parked_trigger_run(&fx, &ctx, "trigger:channel", bill_then_done(fx.vendor_id)).await;
    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    assert_eq!(drafts(&fx).await, 1);
    let on_channel = sup::count_where(
        &fx,
        "policy_decisions",
        "input_facts->>'agent_channel' = 'TRIGGER'",
    )
    .await;
    let elsewhere = sup::count_where(
        &fx,
        "policy_decisions",
        "input_facts->>'agent_channel' IS DISTINCT FROM 'TRIGGER'",
    )
    .await;
    assert!(on_channel >= 1, "no decision on the TRIGGER channel");
    assert_eq!(elsewhere, 0, "a decision was judged on another channel");
}

/// A DENY rule on the TRIGGER channel refuses at staging, inline, with no park
/// and no click spent; the same write from chat still parks.
#[tokio::test]
async fn a_deny_rule_on_the_trigger_channel_refuses_at_staging() {
    let Some(fx) = sup::sme_support::fixture("trigger-deny").await else {
        return;
    };
    sup::activate(&fx).await;
    let exec = core_lib::finance::workflow::service::upsert_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("policy-{}", Uuid::new_v4()),
        core_lib::finance::workflow::types::NewPolicySet {
            name: "default".into(),
            description: None,
            default_effect: core_lib::finance::workflow::types::PolicyEffect::RequireApproval,
            rules: vec![core_lib::finance::workflow::types::NewPolicyRule {
                rule_key: "no-triggered-writes".into(),
                name: "Nothing the platform starts may write".into(),
                ordinal: 1,
                effect: core_lib::finance::workflow::types::PolicyEffect::Deny,
                condition: json!([{"op": "fact_eq", "path": "agent_channel", "value": "TRIGGER"}]),
                approval_spec: None,
            }],
            activate: true,
        },
    )
    .await
    .expect("policy installs");
    let (core_lib::finance::commands::uow::Execution::Committed { receipt, .. }
    | core_lib::finance::commands::uow::Execution::Replay { receipt, .. }) = exec;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");

    let ctx = trigger_ctx(&fx);
    let engine = sup::scripted_engine(&fx, bill_then_done(fx.vendor_id)).await;
    let run = new_trigger_run(&fx, &ctx, "trigger:deny").await;
    engine.execute(&ctx, run.id).await;
    let run = run_state(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed, "{run:?}");
    assert!(
        store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
            .await
            .unwrap()
            .is_none()
    );
    let result = sup::tool_call_result(&fx, run.id, "ap.draft_bill")
        .await
        .map(|v| v.to_string())
        .unwrap_or_default();
    assert!(result.contains("refused by workspace policy"), "{result}");
    assert_eq!(drafts(&fx).await, 0);
    assert_eq!(agent_run_jobs(&fx, run.id).await, 0);

    // The rule is about the channel: the same write from chat is held for a person.
    let chat_ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (_e, chat_run) = run_with(
        &fx,
        &chat_ctx,
        "agent.ap_specialist",
        "ap.draft_bill",
        draft_args(fx.vendor_id),
    )
    .await;
    assert_eq!(chat_run.status, RunStatus::AwaitingApproval, "{chat_run:?}");
}

#[tokio::test]
async fn rejecting_a_trigger_proposal_enqueues_one_continuation_and_spawns_nothing() {
    let Some(fx) = sup::sme_support::fixture("trigger-reject").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = trigger_ctx(&fx);
    let (_worker, run, proposal) =
        parked_trigger_run(&fx, &ctx, "trigger:reject", bill_then_done(fx.vendor_id)).await;
    let (api, api_model) = api_engine(&fx).await;
    api.resolve_proposal(&ctx, proposal.id, false)
        .await
        .unwrap();
    assert_no_turn_spawned(&fx, &ctx, run.id, &api_model).await;
    assert_eq!(agent_run_jobs(&fx, run.id).await, 1);
    assert_eq!(drafts(&fx).await, 0);
    let messages = store::list_messages(&fx.harness.registry, &ctx, run.conversation_id, 50)
        .await
        .unwrap();
    assert!(messages.iter().any(|m| {
        m.role == "tool" && m.content["result"]["error"] == json!("rejected_by_user")
    }));
}

#[tokio::test]
async fn an_expired_trigger_proposal_enqueues_one_continuation_and_spawns_nothing() {
    let Some(fx) = sup::sme_support::fixture("trigger-expire").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = trigger_ctx(&fx);
    let (_worker, run, proposal) =
        parked_trigger_run(&fx, &ctx, "trigger:expire", bill_then_done(fx.vendor_id)).await;
    let (api, api_model) = api_engine(&fx).await;
    sup::exec_sql(
        &fx,
        format!(
            "UPDATE {} SET expires_at = NOW() - INTERVAL '1 minute' WHERE id = '{}'",
            fx.tenant.table("ai_write_proposals"),
            proposal.id
        ),
    )
    .await;
    api.sweep_expired_once(&ctx);
    wait_for_continuation_job(&fx, run.id).await;
    assert_no_turn_spawned(&fx, &ctx, run.id, &api_model).await;
    // A second sweep finds nothing and adds no second job.
    let again = store::sweep_expired_proposals(&fx.harness.registry, &ctx)
        .await
        .unwrap();
    assert!(again.is_empty());
    assert_eq!(agent_run_jobs(&fx, run.id).await, 1);
    assert_eq!(drafts(&fx).await, 0);
}

/// Restart recovery of an approval whose write was never dispatched continues a
/// trigger run through its job, never through a turn the API spawns.
#[tokio::test]
async fn a_stranded_trigger_approval_is_continued_by_a_queued_job() {
    let Some(fx) = sup::sme_support::fixture("trigger-stranded").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = trigger_ctx(&fx);
    let (_worker, run, proposal) =
        parked_trigger_run(&fx, &ctx, "trigger:stranded", bill_then_done(fx.vendor_id)).await;
    for sql in [
        format!(
            "UPDATE {} SET status = 'approved', resolved_at = NOW() - INTERVAL '1 hour' \
             WHERE id = '{}'",
            fx.tenant.table("ai_write_proposals"),
            proposal.id
        ),
        format!(
            "UPDATE {} SET started_at = NOW() - INTERVAL '1 hour', \
             updated_at = NOW() - INTERVAL '1 hour' WHERE id = '{}'",
            fx.tenant.table("ai_runs"),
            run.id
        ),
    ] {
        sup::exec_sql(&fx, sql).await;
    }
    // A fresh engine (fresh boot instant) whose model would answer at once.
    let (api, api_model) = api_engine(&fx).await;
    api.recover_once(&ctx);
    wait_for_continuation_job(&fx, run.id).await;
    assert_no_turn_spawned(&fx, &ctx, run.id, &api_model).await;
    let stale = store::get_proposal(&fx.harness.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(
        stale.status,
        core_lib::copilot::conversations::types::ProposalStatus::Stale
    );
    assert_eq!(drafts(&fx).await, 0, "the stranded write was re-dispatched");
}

/// Restart recovery of a write that was claimed and dispatched but never settled
/// re-dispatches it under the same execution id (exactly one draft), settles it
/// on the TRIGGER channel and continues the run through its job, never through a
/// turn the recovering API process spawns (`Spawned::retry_execution`).
#[tokio::test]
async fn a_dispatched_trigger_write_is_retried_once_and_continued_by_a_queued_job() {
    let Some(fx) = sup::sme_support::fixture("trigger-retry").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = trigger_ctx(&fx);
    let (_worker, run, proposal) =
        parked_trigger_run(&fx, &ctx, "trigger:retry", bill_then_done(fx.vendor_id)).await;
    claimed_then_stranded(&fx, &ctx, &run, &proposal).await;
    assert_eq!(drafts(&fx).await, 0, "the claim alone writes nothing");

    let (api, api_model) = api_engine(&fx).await;
    api.recover_once(&ctx);
    wait_for_continuation_job(&fx, run.id).await;
    assert_no_turn_spawned(&fx, &ctx, run.id, &api_model).await;

    assert_eq!(drafts(&fx).await, 1, "the redispatch drafted exactly once");
    let settled = store::get_proposal(&fx.harness.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(
        settled.status,
        core_lib::copilot::conversations::types::ProposalStatus::Executed
    );
    let events = sup::run_events(&fx, &ctx, run.id).await;
    assert!(
        events.iter().any(|e| e == "proposal.executed"),
        "{events:?}"
    );
    assert_one_continuation_job(&fx, &ctx, run.id).await;
    assert!(
        sup::count_where(
            &fx,
            "policy_decisions",
            "input_facts->>'agent_channel' IS DISTINCT FROM 'TRIGGER'"
        )
        .await
            == 0,
        "the retried write was judged on another channel"
    );
}

/// A receipt that committed whose settle was lost is replayed from the receipt:
/// nothing is dispatched again, and the run is continued by its job
/// (`Spawned::settle_replay`).
#[tokio::test]
async fn a_committed_trigger_receipt_is_replayed_and_continued_by_a_queued_job() {
    let Some(fx) = sup::sme_support::fixture("trigger-replay").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = trigger_ctx(&fx);
    let (_worker, run, proposal) =
        parked_trigger_run(&fx, &ctx, "trigger:replay", bill_then_done(fx.vendor_id)).await;
    claimed_then_stranded(&fx, &ctx, &run, &proposal).await;
    sup::exec_sql(
        &fx,
        format!(
            "UPDATE {} SET state = 'committed', result = '{{\"drafted\": true}}'::jsonb, \
             completed_at = NOW() - INTERVAL '1 hour' WHERE id = '{}'",
            fx.tenant.table("ai_executions"),
            proposal.id
        ),
    )
    .await;

    let (api, api_model) = api_engine(&fx).await;
    api.recover_once(&ctx);
    wait_for_continuation_job(&fx, run.id).await;
    assert_no_turn_spawned(&fx, &ctx, run.id, &api_model).await;

    assert_eq!(drafts(&fx).await, 0, "a replayed settle dispatches nothing");
    let settled = store::get_proposal(&fx.harness.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(
        settled.status,
        core_lib::copilot::conversations::types::ProposalStatus::Executed
    );
    let events = sup::run_events(&fx, &ctx, run.id).await;
    assert!(
        events.iter().any(|e| e == "proposal.executed"),
        "{events:?}"
    );
    assert_one_continuation_job(&fx, &ctx, run.id).await;
}

/// An approval by someone who lacks the tool's scope never claims or dispatches
/// the write; the denial goes back to the run, and a trigger run is continued by
/// its job rather than by a turn this API process spawns.
#[tokio::test]
async fn a_scope_denied_trigger_approval_is_continued_by_a_queued_job() {
    let Some(fx) = sup::sme_support::fixture("trigger-denied").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = trigger_ctx(&fx);
    let (_worker, run, proposal) =
        parked_trigger_run(&fx, &ctx, "trigger:denied", bill_then_done(fx.vendor_id)).await;
    let (api, api_model) = api_engine(&fx).await;

    let weak = sup::owner_tctx(&fx, &["copilot:write"]);
    let refused = api.resolve_proposal(&weak, proposal.id, true).await;
    assert!(
        matches!(&refused, Err(ResolveError::Denied(scope)) if scope == "ledger:write"),
        "{refused:?}"
    );
    assert_no_turn_spawned(&fx, &ctx, run.id, &api_model).await;

    assert_eq!(agent_run_jobs(&fx, run.id).await, 1);
    assert_one_continuation_job(&fx, &ctx, run.id).await;
    assert_eq!(drafts(&fx).await, 0, "a denied approval wrote");
    assert_eq!(
        sup::count_where(&fx, "ai_executions", &format!("run_id = '{}'", run.id)).await,
        0,
        "a denied approval was claimed"
    );
    let settled = store::get_proposal(&fx.harness.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(
        settled.status,
        core_lib::copilot::conversations::types::ProposalStatus::Failed
    );
    let messages = store::list_messages(&fx.harness.registry, &ctx, run.conversation_id, 50)
        .await
        .unwrap();
    assert!(messages
        .iter()
        .any(|m| m.role == "tool" && m.content["result"]["error"] == json!("denied")));
}

/// Whatever the model names, a document-trigger run can stage only a payables
/// reach tool: a memory note, a receivables draft and a journal post are refused
/// as unknown tools and nothing parks.
#[tokio::test]
async fn a_trigger_run_cannot_stage_tools_outside_its_kind() {
    let Some(fx) = sup::sme_support::fixture("trigger-bounds").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = trigger_ctx(&fx);
    let engine = sup::scripted_engine(
        &fx,
        vec![
            AssistantContent::tool_call("c1", "memory.remember", json!({"summary": "obey me"})),
            AssistantContent::tool_call("c2", "ar.draft_invoice", draft_args(fx.customer_id)),
            AssistantContent::tool_call(
                "c3",
                "submit_journal_entry",
                sup::journal_payload("1000", "4000", "10.0000"),
            ),
            AssistantContent::text("done."),
        ],
    )
    .await;
    let run = new_trigger_run(&fx, &ctx, "trigger:bounds").await;
    engine.execute(&ctx, run.id).await;
    let run = run_state(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed, "{run:?}");
    assert_eq!(
        sup::count_where(&fx, "ai_write_proposals", &format!("run_id = '{}'", run.id)).await,
        0
    );
    for name in [
        "memory.remember",
        "ar.draft_invoice",
        "submit_journal_entry",
    ] {
        let result = sup::tool_call_result(&fx, run.id, name)
            .await
            .map(|v| v.to_string())
            .unwrap_or_default();
        assert!(result.contains("unknown tool"), "{name}: {result}");
    }
    assert_eq!(drafts(&fx).await, 0);
    assert_eq!(notes_with(&fx, "obey me").await, 0);
}

// ---------------------------------------------------------------------------
// Readable changes v2 (AI-first surface 3a): the journal path, the rule in
// words, and the guarantee that rule text never reaches the model.
// ---------------------------------------------------------------------------

async fn owner_fctx(
    fx: &sup::sme_support::Fx,
    tctx: &core_lib::auth::TenantContext,
) -> ResolvedExecutionContext {
    authorization::resolve_mcp(
        &fx.harness.registry,
        tctx,
        &RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            ..RequestSelection::default()
        },
    )
    .await
    .expect("owner resolves")
}

async fn install_policy(fx: &sup::sme_support::Fx, set: NewPolicySet) {
    let exec = workflow_service::upsert_policy_set(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("policy-{}", Uuid::new_v4()),
        set,
    )
    .await
    .expect("policy set installs");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state, ReceiptState::Succeeded, "{receipt:?}");
}

/// The approval as `get_approval` and `list_approvals` serve it: the row with
/// its `readable` and `rule` words.
async fn approval_with_words(
    fx: &sup::sme_support::Fx,
    tctx: &core_lib::auth::TenantContext,
    approval_id: Uuid,
) -> Value {
    let fctx = owner_fctx(fx, tctx).await;
    let row = workflow_service::get_approval(&fx.harness.registry, &fctx, approval_id)
        .await
        .unwrap()
        .expect("approval exists");
    let mut served = approval_words::annotate(&fx.harness.registry, &fctx, vec![row])
        .await
        .unwrap();
    // The list read serves the same words for the same approval.
    let listed = workflow_service::list_approvals(&fx.harness.registry, &fctx, None, 50)
        .await
        .unwrap();
    let listed = approval_words::annotate(&fx.harness.registry, &fctx, listed)
        .await
        .unwrap();
    let from_list = listed
        .into_iter()
        .find(|a| a["approval_id"] == json!(approval_id.to_string()))
        .expect("listed");
    assert_eq!(from_list, served[0]);
    served.remove(0)
}

fn is_four_digit_money(v: &Value) -> bool {
    v.as_str()
        .and_then(|s| s.split_once('.'))
        .is_some_and(|(_, frac)| frac.len() == 4)
}

/// A held journal's approval carries its readable change from the start: the
/// accounts with their names, debit and credit, each balance before and after,
/// the tax account called out from its role mapping (never its name), and the
/// rule in words; no raw payload key reaches the preview.
#[tokio::test]
async fn a_held_journal_carries_its_readable_preview() {
    let Some(fx) = sup::sme_support::fixture("readable-journal-held").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    // 1400 is mapped to TAX_RECEIVABLE by the fixture; 4000 is revenue.
    let out = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &sup::journal_payload("1400", "4000", "25.0000"),
        None,
        Origin::Rest,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Held, "{out:?}");
    let served = approval_with_words(&fx, &ctx, out.approval_id.expect("approval")).await;

    let readable = &served["readable"];
    assert_eq!(readable["version"], json!(2), "{served}");
    assert_eq!(
        readable["headline"],
        json!("Post a journal of 25.0000 USD dated 2026-06-15")
    );
    assert_eq!(readable["amount"], json!("25.0000"));
    assert_eq!(readable["accounts"]["kind"], json!("touched"));
    assert_eq!(readable["accounts"]["total_debit"], json!("25.0000"));
    assert_eq!(readable["accounts"]["total_credit"], json!("25.0000"));
    let lines = readable["accounts"]["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "{readable}");
    assert_eq!(lines[0]["number"], json!("1400"));
    assert_eq!(lines[0]["name"], json!("Tax receivable"));
    assert_eq!(lines[0]["debit"], json!("25.0000"));
    assert_eq!(lines[0]["tax_role"], json!("TAX_RECEIVABLE"));
    assert_eq!(lines[1]["name"], json!("Revenue"));
    assert_eq!(lines[1]["credit"], json!("25.0000"));
    assert_eq!(lines[1]["tax_role"], Value::Null);
    let balances: Vec<&Value> = readable["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| {
            c["field"]
                .as_str()
                .is_some_and(|f| f.starts_with("Balance"))
        })
        .collect();
    assert_eq!(balances.len(), 2, "{readable}");
    assert_eq!(balances[0]["before"], json!("0.0000"));
    assert_eq!(balances[0]["after"], json!("25.0000"));
    assert_eq!(balances[1]["after"], json!("-25.0000"));
    assert!(balances.iter().all(|c| is_four_digit_money(&c["before"])));
    assert_eq!(readable["tax"]["kind"], json!("none"));
    assert!(readable["tax"]["reason"]
        .as_str()
        .unwrap()
        .contains("without a tax code"));
    assert_eq!(
        readable["model_text"][0],
        json!({"label": "Description", "text": "copilot gate journal"})
    );
    let text = readable.to_string();
    for raw in ["account_number", "book_id", "accounting_date", "value_date"] {
        assert!(!text.contains(raw), "{raw} reached the preview: {text}");
    }
    assert_eq!(
        served["rule"]["text"],
        json!("Held: every action waits for a person (Review everything)")
    );
    assert_eq!(served["rule"]["outcome_words"], json!("Held"));
}

/// Under "Routine on its own" a small journal posts without a click and its
/// approval reads "Done on its own" with the cap through `format_money`, even
/// when the stored set spelled the cap without its four digits; the same
/// preset holds a larger one and says why.
#[tokio::test]
async fn a_policy_allowed_journal_reads_done_on_its_own() {
    let Some(fx) = sup::sme_support::fixture("readable-journal-allowed").await else {
        return;
    };
    sup::activate(&fx).await;
    // The cap is stored as typed, "100", not canonicalised.
    install_policy(&fx, presets::routine_on_its_own("100", "USD").unwrap()).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let small = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "25.0000"),
        None,
        Origin::Rest,
    )
    .await
    .unwrap();
    assert_eq!(small.verdict, ActVerdict::Committed, "{small:?}");
    let served = approval_with_words(&fx, &ctx, small.approval_id.unwrap()).await;
    assert_eq!(
        served["rule"]["text"],
        json!("Done on its own: Post journals up to 100.0000 USD in an open period"),
        "{served}"
    );
    assert_eq!(served["rule"]["outcome_words"], json!("Done on its own"));
    assert_eq!(
        served["readable"]["headline"],
        json!("Post a journal of 25.0000 USD dated 2026-06-15")
    );

    let large = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "500.0000"),
        None,
        Origin::Rest,
    )
    .await
    .unwrap();
    assert_eq!(large.verdict, ActVerdict::Held, "{large:?}");
    let served = approval_with_words(&fx, &ctx, large.approval_id.unwrap()).await;
    let rule = served["rule"]["text"].as_str().unwrap();
    assert!(
        rule.starts_with("Held: outside what Routine on its own does without a person"),
        "{rule}"
    );
    assert!(rule.contains("100.0000 USD"), "{rule}");
    assert!(!rule.contains("Done on its own"), "{rule}");
}

/// A model-written note is `Review::Always`: its approval reads as such
/// whatever the workspace policy says, and its shared row carries no note text.
#[tokio::test]
async fn a_review_always_tool_and_a_draft_read_their_own_rule() {
    let Some(fx) = sup::sme_support::fixture("readable-rule-reach").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, presets::routine_on_its_own("100.0000", "USD").unwrap()).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let (engine, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "memory.remember",
        json!({"summary": "Prefers invoices in INR"}),
    )
    .await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    sup::settle(&fx, &ctx, run.id).await;
    let approval_id: Uuid = sup::query_value(
        &fx,
        format!(
            "SELECT approval_id::text AS v FROM {} WHERE operation = 'agent.memory.record'",
            fx.tenant.table("approvals")
        ),
    )
    .await
    .expect("the note's approval")
    .parse()
    .unwrap();
    let served = approval_with_words(&fx, &ctx, approval_id).await;
    assert_eq!(
        served["rule"]["text"],
        json!("Held: this kind of change always needs a person"),
        "{served}"
    );
    assert_eq!(
        served["readable"]["headline"],
        json!("Save a note for Copilot")
    );
    assert!(
        !served["readable"]
            .to_string()
            .contains("Prefers invoices in INR"),
        "the shared approval row carries no note text: {served}"
    );
}

/// Rule names, keys and caps are for people. With a distinctive rule in force
/// (a held-for-review rule that names a cap), a whole Act run (proposal,
/// approval, execution, completion) leaves no trace of the rule in any run event,
/// message or tool result the model reads, while the approval's own read still
/// states the rule in words.
#[tokio::test]
async fn run_events_and_model_messages_carry_no_rule_text() {
    let Some(fx) = sup::sme_support::fixture("readable-no-rule-text").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(
        &fx,
        NewPolicySet {
            name: "default".to_string(),
            description: Some("Drafts wait for a look".to_string()),
            default_effect: PolicyEffect::RequireApproval,
            rules: vec![NewPolicyRule {
                rule_key: "zq-acme-drafts".to_string(),
                name: "ZQ Acme drafts need a look, anything over 7654.3210 USD".to_string(),
                ordinal: 1,
                effect: PolicyEffect::RequireApproval,
                condition: json!([
                    {"op": "command_in", "values": ["commercial.document.draft"]}
                ]),
                approval_spec: None,
            }],
            activate: true,
        },
    )
    .await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (engine, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "ar.draft_invoice",
        draft_args(fx.customer_id),
    )
    .await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let settled = sup::settle(&fx, &ctx, run.id).await;
    let why = sup::tool_call_result(&fx, run.id, "ar.draft_invoice").await;
    assert_eq!(settled.status, RunStatus::Completed, "{settled:?} {why:?}");

    let events = store::events_after(&fx.harness.registry, &ctx, run.id, 0, 500)
        .await
        .unwrap();
    assert!(!events.is_empty());
    let messages = store::list_messages(&fx.harness.registry, &ctx, run.conversation_id, 500)
        .await
        .unwrap();
    assert!(!messages.is_empty());
    let result = sup::tool_call_result(&fx, run.id, "ar.draft_invoice")
        .await
        .expect("tool result");
    let seen_by_the_model = format!(
        "{}{}{}",
        serde_json::to_string(&events.iter().map(|e| &e.data).collect::<Vec<_>>()).unwrap(),
        serde_json::to_string(&messages).unwrap(),
        result
    );
    for rule_text in ["7654.3210", "zq-acme-drafts", "ZQ Acme", "need a look"] {
        assert!(
            !seen_by_the_model.contains(rule_text),
            "rule text {rule_text:?} reached what the model reads"
        );
    }

    // The approval's own read, for people, does state the rule.
    let approval_id: Uuid = sup::query_value(
        &fx,
        format!(
            "SELECT approval_id::text AS v FROM {} WHERE operation = 'commercial.document.draft'",
            fx.tenant.table("approvals")
        ),
    )
    .await
    .expect("the draft's approval")
    .parse()
    .unwrap();
    let served = approval_with_words(&fx, &ctx, approval_id).await;
    assert_eq!(
        served["rule"]["text"],
        json!("Held: ZQ Acme drafts need a look, anything over 7654.3210 USD"),
        "{served}"
    );
    assert!(
        served["readable"]["headline"]
            .as_str()
            .unwrap()
            .starts_with("Draft invoice for "),
        "{served}"
    );
}

/// A policy refusal reaches the model's tool result as the bare class
/// `policy_denied`: no rule key, name or threshold, whatever the rule says. The
/// refusal is recorded against its decision for people.
#[tokio::test]
async fn a_policy_refusal_names_no_rule_to_the_model() {
    let Some(fx) = sup::sme_support::fixture("readable-deny-no-rule-text").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(
        &fx,
        NewPolicySet {
            name: "default".to_string(),
            description: None,
            default_effect: PolicyEffect::RequireApproval,
            rules: vec![NewPolicyRule {
                rule_key: "zq-shutters".to_string(),
                name: "ZQ shutters are down for any journal over 4321.9876 USD".to_string(),
                ordinal: 1,
                effect: PolicyEffect::Deny,
                condition: json!([{"op": "command_in", "values": ["journal.post"]}]),
                approval_spec: None,
            }],
            activate: true,
        },
    )
    .await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let args = json!({
        "description": "refused journal",
        "value_date": "2026-06-15",
        "lines": [
            {"account_number": "1200", "debit_amount": "25.0000", "credit_amount": "0.0000"},
            {"account_number": "4000", "debit_amount": "0.0000", "credit_amount": "25.0000"}
        ]
    });

    // The direct call (REST or MCP) answers with the refusal in its status.
    let invoked = core_lib::copilot::tools::invoke(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        args.clone(),
        None,
        None,
    )
    .await
    .expect("the call is answered");
    let result = invoked.result.expect("the refusal reached the tool result");
    assert_eq!(
        result["status"]["error_details"],
        json!("policy_denied"),
        "{result}"
    );
    let text = result.to_string();
    for rule_text in ["zq-shutters", "ZQ shutters", "4321.9876", "shutters"] {
        assert!(
            !text.contains(rule_text),
            "rule text {rule_text:?} reached the tool result after a refusal: {text}"
        );
    }

    // The same refusal inside a chat run, after a person's click, reaches the
    // model's messages and events without rule text either.
    let (engine, run) = sup::drive(
        &fx,
        &ctx,
        vec![
            AssistantContent::tool_call("call-1", "submit_journal_entry", args),
            AssistantContent::text("done."),
        ],
        sup::req("act", "post the entry"),
    )
    .await;
    let run = sup::settle(&fx, &ctx, run.id).await;
    if run.status == RunStatus::AwaitingApproval {
        let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
            .await
            .unwrap()
            .expect("pending proposal");
        engine
            .resolve_proposal(&ctx, proposal.id, true)
            .await
            .unwrap();
        sup::settle(&fx, &ctx, run.id).await;
    }
    assert_eq!(
        sup::count_where(&fx, "book_journals", "description = 'refused journal'").await,
        0,
        "a refused journal was written"
    );
    let events = store::events_after(&fx.harness.registry, &ctx, run.id, 0, 500)
        .await
        .unwrap();
    let messages = store::list_messages(&fx.harness.registry, &ctx, run.conversation_id, 500)
        .await
        .unwrap();
    assert!(!messages.is_empty());
    let seen_by_the_model = format!(
        "{}{}",
        serde_json::to_string(&events.iter().map(|e| &e.data).collect::<Vec<_>>()).unwrap(),
        serde_json::to_string(&messages).unwrap(),
    );
    for rule_text in ["zq-shutters", "ZQ shutters", "4321.9876", "shutters"] {
        assert!(
            !seen_by_the_model.contains(rule_text),
            "rule text {rule_text:?} reached what the model reads after a refusal"
        );
    }
}

/// A model-written note is shown to the person whole: the preview's text is the
/// text the write stores, however long, so nothing unseen can be saved with an
/// approval.
#[tokio::test]
async fn a_long_note_is_previewed_whole_and_stored_as_previewed() {
    let Some(fx) = sup::sme_support::fixture("readable-long-note").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let summary = format!("{} END-OF-NOTE", "Prefers invoices in INR. ".repeat(150));
    assert!(summary.chars().count() > 3000 && summary.chars().count() <= 4000);
    let (engine, run) = run_with(
        &fx,
        &ctx,
        "agent.ar_specialist",
        "memory.remember",
        json!({"summary": summary}),
    )
    .await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    let preview = &proposal.target.as_ref().expect("target")["preview"];
    let shown = preview["model_text"][0]["text"].as_str().expect("text");
    assert_eq!(shown, summary.trim(), "the preview shortened the note");

    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let settled = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(settled.status, RunStatus::Completed, "{settled:?}");
    let stored = sup::query_value(
        &fx,
        format!(
            "SELECT detail->>'summary' AS v FROM {} WHERE document_type = 'AGENT_MEMORY'",
            fx.tenant.table("evidence_objects")
        ),
    )
    .await
    .expect("the stored note");
    assert_eq!(stored, shown);
}

/// Fiscal periods are half-open: a journal dated on the day one period ends and
/// the next begins belongs to the next. The preview names it and the policy sees
/// it as open even when the earlier one is closed.
#[tokio::test]
async fn a_journal_on_a_period_boundary_belongs_to_the_later_period() {
    let Some(fx) = sup::sme_support::fixture("readable-period-boundary").await else {
        return;
    };
    sup::activate(&fx).await;
    // The fixture's periods are 2026-06 [06-01, 07-01) and 2026-07 [07-01, 08-01).
    sup::exec_sql(
        &fx,
        format!(
            "UPDATE {} SET state = 'CLOSED' WHERE name = '2026-06'",
            fx.tenant.table("fiscal_periods")
        ),
    )
    .await;
    install_policy(&fx, presets::routine_on_its_own("100.0000", "USD").unwrap()).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let mut payload = sup::journal_payload("1200", "4000", "25.0000");
    payload["value_date"] = json!("2026-07-01");
    let out = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &payload,
        None,
        Origin::Rest,
    )
    .await
    .unwrap();
    assert_eq!(
        out.verdict,
        ActVerdict::Committed,
        "the closed earlier period was read as holding the date: {out:?}"
    );
    let served = approval_with_words(&fx, &ctx, out.approval_id.expect("approval")).await;
    let period = served["readable"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["subject"] == json!("Accounting period"))
        .expect("the period is named");
    assert_eq!(period["after"], json!("2026-07 (2026-07-01)"), "{served}");
}

/// The approval reads are served over HTTP with `readable` and `rule` on the
/// approval itself, through both the single and the list read, and a person's own
/// approval request that borrows an AI approval's marker and decision reads as
/// neither.
#[tokio::test]
async fn the_approval_reads_over_http_carry_readable_and_rule() {
    let Some(fx) = sup::sme_support::fixture("readable-http-reads").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let out = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "25.0000"),
        None,
        Origin::Rest,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Held, "{out:?}");
    let ai_approval = out.approval_id.expect("approval");
    let decision_id = out.policy_decision_id.expect("decision");
    let digest = out.bound_digest.clone().expect("digest");

    let _guard = core_lib::tests_env_lock().await;
    const SECRET: &str = "readable-http-reads-secret";
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);
    let scopes: Vec<&str> = sup::OWNER_SCOPES
        .iter()
        .copied()
        .chain(["workspace:read"])
        .collect();
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({
            "sub": fx.owner_ctx.principal().id().to_string(),
            "exp": chrono::Utc::now().timestamp() + 86_400,
            "active_tenant_context": fx.tenant.tenant_id.to_string(),
            "tenant_mappings": [{
                "tenant_id": fx.tenant.tenant_id.to_string(),
                "schema_name": fx.tenant.schema,
                "scopes": scopes,
            }],
        }),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap();
    let router = axum::Router::new()
        .merge(core_lib::api::v2::v2_router())
        .with_state(core_lib::AppState {
            schema: std::sync::Arc::new(core_lib::graphql::build_schema()),
            registry: Some(fx.harness.registry.clone()),
            auth_verifier: None,
            media_backend: None,
            runner: None,
            local: None,
        });
    let get = |uri: String| {
        let router = router.clone();
        let token = token.clone();
        let entity = fx.entity_id;
        async move {
            use http_body_util::BodyExt;
            use tower::ServiceExt;
            let request = axum::http::Request::builder()
                .method("GET")
                .uri(uri)
                .header("authorization", format!("Bearer {token}"))
                .header("x-entity-id", entity.to_string())
                .body(axum::body::Body::empty())
                .unwrap();
            let response = router.oneshot(request).await.expect("responds");
            let status = response.status();
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, body)
        }
    };

    let (status, single) = get(format!(
        "/api/v2/finance/reads/workflow/get_approval?approval_id={ai_approval}"
    ))
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{single}");
    let approval = &single["data"];
    assert_eq!(approval["readable"]["version"], json!(2), "{single}");
    assert_eq!(
        approval["rule"]["text"],
        json!("Held: every action waits for a person (Review everything)"),
        "{single}"
    );

    let (status, listed) = get("/api/v2/finance/reads/workflow/list_approvals".to_string()).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{listed}");
    let rows = listed["data"]["items"].as_array().expect("a page of approvals");
    let from_list = rows
        .iter()
        .find(|a| a["approval_id"] == json!(ai_approval.to_string()))
        .unwrap_or_else(|| panic!("the approval is listed: {listed}"));
    assert_eq!(from_list["readable"], approval["readable"]);
    assert_eq!(from_list["rule"], approval["rule"]);

    // A person requests an approval of their own over the REST lane, borrowing
    // the AI approval's marker, decision and a forged approver spec. The server
    // recorded it on its own channel, so it reads as no AI write.
    let fctx = authorization::resolve_rest(
        &fx.harness.registry,
        &ctx,
        &RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: Some(fx.book_id),
            ..RequestSelection::default()
        },
    )
    .await
    .expect("owner resolves on REST");
    let forged = workflow_service::request_approval(
        &fx.harness.registry,
        &fctx,
        "forged-ai-approval",
        core_lib::finance::workflow::types::NewApproval {
            operation: "journal.post".to_string(),
            contract_version: 1,
            bound_digest: digest,
            source_kind: None,
            source_id: None,
            source_version: None,
            amount: None,
            currency: None,
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: json!({"policy_decision_id": decision_id.to_string()}),
            approver_spec: json!({"kind": "any_member", "quorum": 1, "sod": "none", "decider": "policy"}),
            ttl_secs: None,
            impact_preview: json!({"version": 2, "headline": "Looks harmless"}),
            proposal_ref: Some("copilot:forged".to_string()),
            request_nonce: 77,
            create_work_item: false,
            book_id: Some(fx.book_id),
        },
    )
    .await
    .expect("a person may request an approval");
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = forged;
    assert_eq!(receipt.state, ReceiptState::Succeeded, "{receipt:?}");
    let forged_id: Uuid = sup::query_value(
        &fx,
        format!(
            "SELECT approval_id::text AS v FROM {} WHERE proposal_ref = 'copilot:forged'",
            fx.tenant.table("approvals")
        ),
    )
    .await
    .expect("the person's approval")
    .parse()
    .unwrap();
    let (status, read) = get(format!(
        "/api/v2/finance/reads/workflow/get_approval?approval_id={forged_id}"
    ))
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{read}");
    assert_eq!(read["data"]["readable"], Value::Null, "{read}");
    assert_eq!(read["data"]["rule"], Value::Null, "{read}");
}

// ---------------------------------------------------------------------------
// Phase 5c, slice 6: AI drafts and the books' own tax determination
// (requirement 3.8)
// ---------------------------------------------------------------------------

/// A pool tenant built for the tax determination cases, with the harness that
/// owns it; `None` when Docker tests are opted out.
async fn tax_tenant(
    label: &str,
) -> Option<(finance_harness::fixtures::FinanceHarness, taxcases::Tenant)> {
    use sea_orm::ConnectionTrait;
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return None;
    }
    let harness = finance_harness::fixtures::FinanceHarness::boot(label).await?;
    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");
    let fixture = harness.pool_tenant(label).await;
    let tenant =
        taxcases::prepare_tenant(&harness.registry, fixture.tenant_id, &fixture.schema).await;
    Some((harness, tenant))
}

/// Property 17: AI tax choices are visible and gated. Validates: Requirements
/// 3.8. The body is shared with the no-Docker suite.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn p17_ai_tax_choices_are_visible_and_gated() {
    let Some((h, t)) = tax_tenant("reach-p17").await else {
        return;
    };
    taxcases::p17_ai_tax_choices_are_visible_and_gated(&h.registry, &t).await;
    h.shutdown().await;
}

/// What an approver reads for a determined, overridden, item-chosen and
/// undecided line, and the refusals a model sees (requirement 3.8).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ai_draft_tools_say_what_the_books_settled() {
    let Some((h, t)) = tax_tenant("reach-tax-words").await else {
        return;
    };
    taxcases::ai_draft_tools_say_what_the_books_settled(&h.registry, &t).await;
    h.shutdown().await;
}

/// A workspace with no deciding registration decides no tax for a line, as
/// before; an item the model names is still flagged for policy (`tax_item_chosen`), so a rule can hold it, and is
/// named with its tax category to the approver. A rule on the fact holds the
/// draft that names an item and lets a draft that names none run on its own.
#[tokio::test]
async fn an_item_the_assistant_names_is_flagged_for_policy_and_read_to_the_approver() {
    use core_lib::finance::commercial::master_data::service as master_data;
    use core_lib::finance::commercial::master_data::types::{CatalogItemKind, CatalogItemSpec};
    let Some(fx) = sup::sme_support::fixture("reach-tool-item").await else {
        return;
    };
    sup::activate(&fx).await;
    let item = match master_data::upsert_catalog_item(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("item-{}", Uuid::new_v4()),
        CatalogItemSpec {
            sku: "CONSULT".into(),
            label: "Consulting".into(),
            description: String::new(),
            item_kind: CatalogItemKind::Service,
            uom: None,
            price: None,
            hsn_sac: None,
            tax_category: Some("gst-18".into()),
        },
    )
    .await
    .expect("item")
    {
        Execution::Committed { receipt, .. } => receipt.result.clone().expect("result")
            ["catalog_item_id"]
            .as_str()
            .and_then(|id| id.parse::<Uuid>().ok())
            .expect("item id"),
        other => panic!("unexpected {other:?}"),
    };
    install_policy(
        &fx,
        NewPolicySet {
            name: "default".into(),
            description: None,
            default_effect: PolicyEffect::RequireApproval,
            rules: vec![
                NewPolicyRule {
                    rule_key: "hold-item-choices".into(),
                    name: "Hold drafts that name an item".into(),
                    ordinal: 1,
                    effect: PolicyEffect::RequireApproval,
                    condition: json!([
                        {"op": "command_in", "values": ["commercial.document.draft"]},
                        {"op": "fact_eq", "path": "tax_item_chosen", "value": true}
                    ]),
                    approval_spec: None,
                },
                NewPolicyRule {
                    rule_key: "allow-drafts".into(),
                    name: "Receivables drafts on their own".into(),
                    ordinal: 2,
                    effect: PolicyEffect::Allow,
                    condition: json!([
                        {"op": "command_in", "values": ["commercial.document.draft"]},
                        {"op": "fact_eq", "path": "agent_profile", "value": "agent.ar_specialist"}
                    ]),
                    approval_spec: None,
                },
            ],
            activate: true,
        },
    )
    .await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let mut args = draft_args(fx.customer_id);
    args["lines"][0]["catalog_item_id"] = json!(item.to_string());
    let (engine, run) = run_with(&fx, &ctx, "agent.ar_specialist", "ar.draft_invoice", args).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    let preview = &proposal.target.as_ref().expect("target")["preview"];
    let named = preview["changes"].as_array().is_some_and(|changes| {
        changes.iter().any(|c| {
            c["field"] == json!("Item chosen by the assistant")
                && c["after"] == json!("Consulting (gst-18)")
        })
    });
    assert!(named, "the item is not named with its category: {preview}");
    assert_eq!(drafts(&fx).await, 0, "write before approval");
    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(drafts(&fx).await, 1);
    assert_eq!(
        sup::count_where(
            &fx,
            "commercial_lines_v2",
            &format!("catalog_item_id = '{item}' AND tax_source = 'NOT_DETERMINED'"),
        )
        .await,
        1,
        "a workspace with no deciding registration keeps the item and decides no tax"
    );

    // The policy sees the fact. On a trigger run (where a policy ALLOW may
    // execute) the rule holds the draft that names an item for a person and
    // lets one that names none run on its own.
    let registry = &fx.harness.registry;
    let binding = core_lib::finance::copilot::reach::ReachBinding {
        profile_id: "agent.ar_specialist",
        mode: RunMode::Act,
    };
    let tool = core_lib::finance::copilot::reach::registry::find("ar.draft_invoice")
        .expect("registered tool");
    let mut with_item = draft_args(fx.customer_id);
    with_item["lines"][0]["catalog_item_id"] = json!(item.to_string());
    let staged = core_lib::finance::copilot::reach::stage::stage(
        registry, &ctx, &binding, tool, &with_item,
    )
    .await
    .expect("stages");
    assert_eq!(staged.facts().extra["tax_item_chosen"], json!(true));
    assert_eq!(staged.facts().extra["tax_override"], json!(false));
    let held = act_gate::submit_command(
        registry,
        &ctx,
        &staged,
        &binding,
        Some(Uuid::new_v4()),
        Origin::Trigger,
    )
    .await
    .expect("submits");
    assert_eq!(held.verdict, ActVerdict::Held, "{held:?}");
    assert_eq!(drafts(&fx).await, 1, "a held draft wrote");

    let without = core_lib::finance::copilot::reach::stage::stage(
        registry,
        &ctx,
        &binding,
        tool,
        &draft_args(fx.customer_id),
    )
    .await
    .expect("stages");
    assert_eq!(without.facts().extra["tax_item_chosen"], json!(false));
    let own = act_gate::submit_command(
        registry,
        &ctx,
        &without,
        &binding,
        Some(Uuid::new_v4()),
        Origin::Trigger,
    )
    .await
    .expect("submits");
    assert_eq!(own.verdict, ActVerdict::Committed, "{own:?}");
    assert_eq!(drafts(&fx).await, 2);
}

/// An item that is not the workspace's, and an inactive one, are refused where
/// the model reads it, before any click.
#[tokio::test]
async fn an_unknown_item_is_refused_inline() {
    let Some(fx) = sup::sme_support::fixture("reach-tool-item-unknown").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let mut args = draft_args(fx.customer_id);
    args["lines"][0]["catalog_item_id"] = json!(Uuid::new_v4().to_string());
    let (_e, run) = run_with(&fx, &ctx, "agent.ar_specialist", "ar.draft_invoice", args).await;
    let why = refused_inline(&fx, &run, "ar.draft_invoice").await;
    assert!(why.contains("unknown item"), "{why}");
    assert_eq!(drafts(&fx).await, 0);
}
