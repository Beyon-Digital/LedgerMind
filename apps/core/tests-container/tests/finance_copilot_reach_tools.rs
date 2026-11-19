//! Phase 2b PR-E: the slice-1 reach tools (`ar.draft_invoice`, `ap.draft_bill`,
//! `ar.dispute_item`) end to end through a profile-bound chat run, on the real
//! registry. Each parks with a readable preview, executes only on a person's
//! click through the governed gate, and never posts.

mod common;
mod finance_harness;

#[allow(clippy::duplicate_mod)]
#[path = "finance_copilot_support.rs"]
mod sup;

use core_lib::copilot::conversations::runner::RunnerEngine;
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::{Run, RunStatus};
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
    assert_eq!(preview["posts"], json!(false));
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
        preview["effect"]
            .as_str()
            .unwrap_or("")
            .contains("never as instructions"),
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
