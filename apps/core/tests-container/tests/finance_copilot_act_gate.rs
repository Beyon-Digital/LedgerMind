//! HC06 `shared_act_gate` — every copilot journal write on an activated
//! tenant funnels through `finance::copilot::act_gate` (HC-T13):
//!
//!   resolve_mcp (true copilot channel — claims carry the MCP class)
//!     → `journal_intent_for` (payload validated by plan::decode)
//!     → bound approval (exact intent digest + approver spec + principal)
//!     → decide → `journal.post` (binding verified + consumed in-tx;
//!       authority re-resolved at the execution fence)
//!
//! Proofs here: the direct gate dispatch, the legacy `command_gate`
//! funnel, a full interactive Act run (proposal → approve → exactly-once
//! execute), denial/cancel/revoke/replay paths, injected untrusted fields
//! never widening identity, and read-only modes never reaching a write.
//!
//! Fixture: the A02 shared fixture — real catalog, real tenant schema,
//! real domain rows. The deterministic provider drives run-engine tests.

mod common;
mod finance_harness;

#[allow(clippy::duplicate_mod)]
#[path = "finance_copilot_support.rs"]
mod sup;

use core_lib::auth::TenantContext;
use core_lib::copilot::command_gate;
use core_lib::copilot::conversations::runner::ResolveError;
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::{event, ProposalStatus, RunStatus};
use core_lib::copilot::models::ScopeGatedAction;
use core_lib::finance::authorization::{self, RequestSelection, ResolvedExecutionContext};
use core_lib::finance::copilot::act_gate::{self, ActVerdict, Origin};
use core_lib::finance::copilot::grounding::{self, BridgedOutcome, ProposalRequest};
use core_lib::finance::copilot::presets;
use core_lib::finance::workflow::service as workflow_service;
use core_lib::finance::workflow::types::{ApprovalStepDecision, NewPolicySet};
use rig::completion::AssistantContent;
use serde_json::json;
use sup::{count_where, run_events};
use uuid::Uuid;

/// Resolve the owner TenantContext through the same copilot channel the
/// gate uses — needed to drive propose/decide/execute directly in the
/// binding tests.
async fn owner_fctx(fx: &sup::sme_support::Fx, tctx: &TenantContext) -> ResolvedExecutionContext {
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

/// The journal a scripted model proposes — `JournalEntrySpec` args shape.
fn spec_args() -> serde_json::Value {
    json!({
        "description": "copilot gate journal",
        "value_date": "2026-06-15",
        "lines": [
            {"account_number": "1200", "debit_amount": "25.0000", "credit_amount": "0.0000"},
            {"account_number": "4000", "debit_amount": "0.0000", "credit_amount": "25.0000"}
        ]
    })
}

async fn journals_written(fx: &sup::sme_support::Fx) -> i64 {
    sup::count_where(fx, "book_journals", "description = 'copilot gate journal'").await
}

async fn receipt_channel(fx: &sup::sme_support::Fx, command_id: Uuid) -> Option<String> {
    sup::query_value(
        fx,
        format!(
            "SELECT channel::text AS v FROM {} WHERE command_id = '{command_id}'",
            fx.tenant.table("command_receipts")
        ),
    )
    .await
}

async fn journal_entity(fx: &sup::sme_support::Fx, command_id: Uuid) -> Option<String> {
    sup::query_value(
        fx,
        format!(
            "SELECT entity_id::text AS v FROM {} WHERE command_id = '{command_id}'",
            fx.tenant.table("book_journals")
        ),
    )
    .await
}

// ---------------------------------------------------------------------------
// Direct gate dispatch — the canonical chain end to end
// ---------------------------------------------------------------------------

/// `submit_journal` on an activated tenant mints an approval bound to the
/// exact intent digest, decides it, and executes `journal.post` — the
/// journal row's `command_id` traces back to the canonical receipt whose
/// claim channel is MCP (the true copilot channel, not a REST lie).
#[tokio::test]
async fn act_gate_commits_journal_with_bound_approval() {
    let Some(fx) = sup::sme_support::fixture("hc06-gate-commit").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let exec_id = Uuid::new_v4();

    let out = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "25.0000"),
        Some(exec_id),
        core_lib::finance::copilot::act_gate::Origin::Human,
    )
    .await
    .unwrap();

    assert_eq!(out.verdict, ActVerdict::Committed, "{:?}", out.error);
    assert!(out.approval_id.is_some());
    assert!(out.bound_digest.is_some());
    let command_id = out.command_id.expect("committed command id");
    assert_eq!(journals_written(&fx).await, 1);
    // The three canonical commands carry the anchored idempotency keys.
    for suffix in ["request", "decide", "post"] {
        assert!(
            sup::query_value(
                &fx,
                format!(
                    "SELECT 1::text AS v FROM {} WHERE idempotency_key = 'copilot-act:{exec_id}:{suffix}' AND state = 'SUCCEEDED'",
                    fx.tenant.table("command_receipts")
                )
            )
            .await
            .is_some(),
            "missing {suffix} receipt"
        );
    }
    // The claim class is MCP — the true copilot channel.
    assert_eq!(
        receipt_channel(&fx, command_id).await.as_deref(),
        Some("MCP")
    );
    // And the write landed under the activated entity, bound book.
    assert_eq!(
        journal_entity(&fx, command_id).await.as_deref(),
        Some(fx.entity_id.to_string().as_str())
    );
}

/// Repeating the same durable execution id replays the recorded receipts —
/// one journal total, never a double-post (the claim-dedupe guarantee the
/// legacy `execution_id` index provided, now through the command layer).
#[tokio::test]
async fn act_gate_replays_same_execution_id() {
    let Some(fx) = sup::sme_support::fixture("hc06-gate-replay").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let exec_id = Uuid::new_v4();
    let payload = sup::journal_payload("1200", "4000", "25.0000");

    let first = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &payload,
        Some(exec_id),
        core_lib::finance::copilot::act_gate::Origin::Human,
    )
    .await
    .unwrap();
    assert_eq!(first.verdict, ActVerdict::Committed, "{:?}", first.error);

    let second = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &payload,
        Some(exec_id),
        core_lib::finance::copilot::act_gate::Origin::Human,
    )
    .await
    .unwrap();
    assert_eq!(second.verdict, ActVerdict::Committed);
    assert!(second.deduplicated, "replay not marked deduplicated");
    assert_eq!(journals_written(&fx).await, 1, "double post");
}

/// A principal that cannot resolve on the canonical lane is DENIED —
/// refused before any approval is staged or any write occurs.
#[tokio::test]
async fn act_gate_denies_unresolvable_principal() {
    let Some(fx) = sup::sme_support::fixture("hc06-gate-deny").await else {
        return;
    };
    sup::activate(&fx).await;
    let stranger = sup::stranger_user(&fx).await;
    let ctx = sup::member_tctx(&fx, stranger, sup::OWNER_SCOPES);

    let out = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "25.0000"),
        Some(Uuid::new_v4()),
        core_lib::finance::copilot::act_gate::Origin::Human,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Denied, "{out:?}");
    assert_eq!(journals_written(&fx).await, 0);
}

/// An unactivated tenant never reaches the canonical chain — the dispatch
/// fails honestly (`tenant_not_activated`), no approval staged.
#[tokio::test]
async fn act_gate_fails_on_unactivated_tenant() {
    let Some(fx) = sup::sme_support::fixture("hc06-gate-unact").await else {
        return;
    };
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let out = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "25.0000"),
        Some(Uuid::new_v4()),
        core_lib::finance::copilot::act_gate::Origin::Human,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Failed);
    assert!(
        out.error
            .as_deref()
            .unwrap_or("")
            .contains("tenant_not_activated"),
        "{:?}",
        out.error
    );
    assert_eq!(journals_written(&fx).await, 0);
}

/// The approval binds the EXACT intent: executing the same approval with a
/// mutated intent is a recorded denial; the original intent still
/// executes under it (binding verified at the execution fence).
#[tokio::test]
async fn approval_binds_exact_plan_and_rejects_mutation() {
    let Some(fx) = sup::sme_support::fixture("hc06-gate-bind").await else {
        return;
    };
    sup::activate(&fx).await;
    // Resolve the owner principal through the same channel the gate uses.
    let tctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let fctx = owner_fctx(&fx, &tctx).await;

    let intent = grounding::journal_intent_for(
        &fx.harness.registry,
        &fctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "25.0000"),
    )
    .await
    .unwrap();

    let handle = grounding::propose(
        &fx.harness.registry,
        &fctx,
        ProposalRequest {
            intent: intent.clone(),
            approver_spec: json!({"kind":"any_member","quorum":1,"sod":"none"}),
            policy_versions: json!({}),
            impact_preview: json!({}),
            proposal_ref: Some("copilot:binding-test".into()),
            request_nonce: 1,
            ttl_secs: None,
            create_work_item: false,
            idempotency_key: format!("hc06-bind:{}:request", Uuid::new_v4()),
        },
    )
    .await
    .unwrap();
    workflow_service::decide_approval(
        &fx.harness.registry,
        &fctx,
        &format!("hc06-bind:{}:decide", Uuid::new_v4()),
        handle.approval_id,
        ApprovalStepDecision::Approve,
        Some("approved".to_string()),
    )
    .await
    .unwrap();

    // Mutated intent under the SAME approval — a changed amount is a
    // different digest; the binding verification must refuse it.
    let mut mutated = intent.clone();
    mutated.payload = sup::journal_payload("1200", "4000", "999.0000");
    let bad = grounding::execute(
        &fx.harness.registry,
        &fctx,
        handle.approval_id,
        &format!("hc06-bind:{}:post-bad", Uuid::new_v4()),
        &mutated,
    )
    .await;
    let refused = match bad {
        Err(_) => true,
        Ok(exec) => matches!(
            BridgedOutcome::from_execution(exec),
            BridgedOutcome::Denied { .. }
        ),
    };
    assert!(
        refused,
        "mutated intent executed under the original approval"
    );

    // The original intent under the same approval commits — the approval
    // was bound, not consumed by the refused attempt.
    let good = grounding::execute(
        &fx.harness.registry,
        &fctx,
        handle.approval_id,
        &format!("hc06-bind:{}:post", Uuid::new_v4()),
        &intent,
    )
    .await
    .unwrap();
    assert!(matches!(
        BridgedOutcome::from_execution(good),
        BridgedOutcome::Committed { .. }
    ));
}

/// Revoking the minted approval between decide and execute records a
/// denial — the cancellation path is covered, not assumed.
#[tokio::test]
async fn revoked_approval_denies_execution() {
    let Some(fx) = sup::sme_support::fixture("hc06-gate-revoke").await else {
        return;
    };
    sup::activate(&fx).await;
    let tctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let fctx = owner_fctx(&fx, &tctx).await;

    let intent = grounding::journal_intent_for(
        &fx.harness.registry,
        &fctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "25.0000"),
    )
    .await
    .unwrap();
    let handle = grounding::propose(
        &fx.harness.registry,
        &fctx,
        ProposalRequest {
            intent: intent.clone(),
            approver_spec: json!({"kind":"any_member","quorum":1,"sod":"none"}),
            policy_versions: json!({}),
            impact_preview: json!({}),
            proposal_ref: None,
            request_nonce: 1,
            ttl_secs: None,
            create_work_item: false,
            idempotency_key: format!("hc06-rev:{}:request", Uuid::new_v4()),
        },
    )
    .await
    .unwrap();
    workflow_service::decide_approval(
        &fx.harness.registry,
        &fctx,
        &format!("hc06-rev:{}:decide", Uuid::new_v4()),
        handle.approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .unwrap();
    // The approver revokes before execution.
    workflow_service::revoke_approval(
        &fx.harness.registry,
        &fctx,
        &format!("hc06-rev:{}:revoke", Uuid::new_v4()),
        handle.approval_id,
        Some("withdrawing".to_string()),
    )
    .await
    .unwrap();

    let exec = grounding::execute(
        &fx.harness.registry,
        &fctx,
        handle.approval_id,
        &format!("hc06-rev:{}:post", Uuid::new_v4()),
        &intent,
    )
    .await;
    let denied = match exec {
        Err(_) => true,
        Ok(e) => matches!(
            BridgedOutcome::from_execution(e),
            BridgedOutcome::Denied { .. } | BridgedOutcome::Failed { .. }
        ),
    };
    assert!(denied, "revoked approval still executed");
    assert_eq!(journals_written(&fx).await, 0);
}

/// Untrusted payload fields — injected `tenant_id`, `principal_id`,
/// `scopes` — never widen the resolved identity: the write lands under
/// the *approver's* principal and the activated entity, always.
#[tokio::test]
async fn untrusted_payload_cannot_widen_scope_or_principal() {
    let Some(fx) = sup::sme_support::fixture("hc06-gate-inject").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let mut payload = sup::journal_payload("1200", "4000", "25.0000");
    payload["tenant_id"] = json!(Uuid::new_v4().to_string());
    payload["user_id"] = json!(Uuid::new_v4().to_string());
    payload["principal_id"] = json!(Uuid::new_v4().to_string());
    payload["scopes"] = json!(["*"]);
    payload["capabilities"] = json!(["*"]);

    let out = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &payload,
        Some(Uuid::new_v4()),
        core_lib::finance::copilot::act_gate::Origin::Human,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Committed, "{:?}", out.error);
    let command_id = out.command_id.unwrap();
    // Bound identity comes from the resolved context, never the payload.
    let principal = sup::query_value(
        &fx,
        format!(
            "SELECT principal_id::text AS v FROM {} WHERE command_id = '{command_id}'",
            fx.tenant.table("command_receipts")
        ),
    )
    .await
    .unwrap();
    assert_eq!(principal, fx.owner_ctx.principal().id().to_string());
    assert_eq!(
        journal_entity(&fx, command_id).await.as_deref(),
        Some(fx.entity_id.to_string().as_str())
    );
}

// ---------------------------------------------------------------------------
// command_gate funnel — legacy callers land on the same canonical chain
// ---------------------------------------------------------------------------

/// `command_gate::submit` for `bookManualJournalEntry` routes through the
/// Act gate on an activated tenant — audited COMMAND_SUBMITTED first,
/// then the bound-approval chain.
#[tokio::test]
async fn command_gate_journal_uses_shared_act_gate() {
    let Some(fx) = sup::sme_support::fixture("hc06-cgate").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let exec_id = Uuid::new_v4();

    let result = command_gate::submit(
        &fx.harness.registry,
        &ctx,
        ScopeGatedAction {
            name: "bookManualJournalEntry".to_string(),
            payload: sup::journal_payload("1200", "4000", "25.0000"),
            aggregate_id: Uuid::new_v4().to_string(),
            expected_version: 0,
        },
        "journal",
        None,
        Some(exec_id),
        core_lib::finance::copilot::act_gate::Origin::Human,
    )
    .await
    .unwrap();

    assert!(result.submitted);
    assert!(!result.authorization_denied, "gate denied: {result:?}");
    let status = result.status.expect("committed status");
    assert!(status.success, "{status:?}");
    assert!(result.audit_id.is_some(), "COMMAND_SUBMITTED audit missing");
    assert_eq!(journals_written(&fx).await, 1);
    // The receipts behind this dispatch carry the MCP claim class.
    assert!(
        sup::query_value(
            &fx,
            format!(
                "SELECT 1::text AS v FROM {} WHERE idempotency_key = 'copilot-act:{exec_id}:post' AND channel = 'MCP'",
                fx.tenant.table("command_receipts")
            )
        )
        .await
        .is_some(),
        "canonical receipt not on the MCP claim class"
    );
}

/// A scope-less ctx is refused BEFORE audit/forward — the old gate rule
/// is preserved on top of the canonical chain.
#[tokio::test]
async fn command_gate_scope_check_precedes_canonical() {
    let Some(fx) = sup::sme_support::fixture("hc06-cgate-deny").await else {
        return;
    };
    sup::activate(&fx).await;
    // ledger:read only — the ledger:write gate action refuses outright.
    let ctx = sup::member_tctx(&fx, Uuid::new_v4(), &["ledger:read"]);
    let result = command_gate::submit(
        &fx.harness.registry,
        &ctx,
        ScopeGatedAction {
            name: "bookManualJournalEntry".to_string(),
            payload: sup::journal_payload("1200", "4000", "25.0000"),
            aggregate_id: Uuid::new_v4().to_string(),
            expected_version: 0,
        },
        "journal",
        None,
        None,
        core_lib::finance::copilot::act_gate::Origin::Human,
    )
    .await
    .unwrap();
    assert!(!result.submitted);
    assert!(result.authorization_denied);
    assert_eq!(journals_written(&fx).await, 0);
}

// ---------------------------------------------------------------------------
// Interactive Act run — the durable proposal path (HC-T13)
// ---------------------------------------------------------------------------

/// Scripted Act run proposing `submit_journal_entry`: the run parks on a
/// durable write proposal; approval executes through the shared gate
/// exactly once — journal row, PROPOSAL_EXECUTED event, tool result
/// resumed to the model. Re-resolving is stale, never a second write.
#[tokio::test]
async fn act_run_proposal_executes_exactly_once_on_approve() {
    let Some(fx) = sup::sme_support::fixture("hc06-run-act").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let (engine, run) = sup::drive(
        &fx,
        &ctx,
        vec![
            AssistantContent::tool_call("call-1", "submit_journal_entry", spec_args()),
            AssistantContent::text("posted."),
        ],
        sup::req("act", "post the adjusting entry"),
    )
    .await;
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    assert_eq!(journals_written(&fx).await, 0, "write before approval");

    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("no pending proposal");
    assert_eq!(proposal.tool, "submit_journal_entry");

    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let settled = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(settled.status, RunStatus::Completed, "{settled:?}");
    assert_eq!(journals_written(&fx).await, 1);
    let events = run_events(&fx, &ctx, run.id).await;
    assert!(
        events.iter().any(|t| t == event::PROPOSAL_EXECUTED),
        "{events:?}"
    );
    // The resumed model saw the real committed result, not a stub.
    let result = sup::tool_call_result(&fx, run.id, "submit_journal_entry")
        .await
        .expect("tool result");
    assert_eq!(result["status"]["success"], json!(true), "{result}");

    // Re-resolving the settled proposal is stale — never a second write.
    let replay = engine.resolve_proposal(&ctx, proposal.id, true).await;
    assert!(matches!(replay, Err(ResolveError::Stale)), "{replay:?}");
    assert_eq!(journals_written(&fx).await, 1);
}

/// A cancelled run never dispatches: parked proposal + cancel → cancelled
/// run, proposal no longer pending, zero journals.
#[tokio::test]
async fn act_run_cancelled_before_approval_writes_nothing() {
    let Some(fx) = sup::sme_support::fixture("hc06-run-cancel").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let (engine, run) = sup::drive(
        &fx,
        &ctx,
        vec![AssistantContent::tool_call(
            "call-1",
            "submit_journal_entry",
            spec_args(),
        )],
        sup::req("act", "post it"),
    )
    .await;
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    engine.cancel_run(&ctx, run.id).await.unwrap();
    let cancelled = store::get_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap();
    assert_eq!(cancelled.status, RunStatus::Cancelled, "{cancelled:?}");
    assert_eq!(journals_written(&fx).await, 0);
    // The parked proposal cannot be approved after cancel.
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap();
    assert!(
        proposal.is_none() || proposal.unwrap().status != ProposalStatus::Pending,
        "cancelled run still has a live proposal"
    );
}

/// Re-resolution of authority at execution: an approver WITHOUT the
/// tool's required scope is denied at the claim — the proposal settles
/// failed, the model sees the denial, nothing writes.
#[tokio::test]
async fn act_run_re_resolves_authority_at_execution() {
    let Some(fx) = sup::sme_support::fixture("hc06-run-deny").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let (engine, run) = sup::drive(
        &fx,
        &ctx,
        vec![AssistantContent::tool_call(
            "call-1",
            "submit_journal_entry",
            spec_args(),
        )],
        sup::req("act", "post it"),
    )
    .await;
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .unwrap();

    // Approver carries ledger:read only — the claim re-check denies.
    let weak = TenantContext {
        scopes: vec!["ledger:read".to_string()],
        ..ctx.clone()
    };
    let denied = engine.resolve_proposal(&weak, proposal.id, true).await;
    assert!(matches!(denied, Err(ResolveError::Denied(_))), "{denied:?}");
    assert_eq!(journals_written(&fx).await, 0);
}

/// Ask is read-only end to end: a scripted write call in Ask mode never
/// reaches a proposal — the model simply doesn't have the tool.
#[tokio::test]
async fn ask_mode_never_stages_a_write() {
    let Some(fx) = sup::sme_support::fixture("hc06-ask-ro").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let (_e, run) = sup::drive(
        &fx,
        &ctx,
        vec![
            AssistantContent::tool_call("call-1", "submit_journal_entry", spec_args()),
            AssistantContent::text("cannot write in ask mode"),
        ],
        sup::req("ask", "post the entry"),
    )
    .await;
    let events = run_events(&fx, &ctx, run.id).await;
    assert!(
        !events.iter().any(|t| t == event::PROPOSAL_EXECUTED),
        "{events:?}"
    );
    assert_eq!(
        count_where(&fx, "ai_write_proposals", &format!("run_id = '{}'", run.id)).await,
        0,
        "ask staged a write proposal"
    );
    assert_eq!(journals_written(&fx).await, 0);
}

// ---------------------------------------------------------------------------
// ADR-0011 — the policy verdict decides what an AI write may do
// ---------------------------------------------------------------------------

/// Activate `set` as the workspace's `default` policy set through the real
/// command, as a person holding `policy:manage` would.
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
        core_lib::finance::commands::uow::Execution::Committed { receipt, .. }
        | core_lib::finance::commands::uow::Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(
        receipt.state,
        core_lib::finance::commands::types::ReceiptState::Succeeded,
        "{receipt:?}"
    );
}

async fn count_rows(fx: &sup::sme_support::Fx, table: &str, cond: &str) -> i64 {
    sup::count_where(fx, table, cond).await
}

async fn approval_state(fx: &sup::sme_support::Fx, approval_id: Uuid) -> Option<String> {
    sup::query_value(
        fx,
        format!(
            "SELECT state::text AS v FROM {} WHERE approval_id = '{approval_id}'",
            fx.tenant.table("approvals")
        ),
    )
    .await
}

/// On the default preset a write with no person's decision (REST or MCP) never
/// posts: it waits as an approval with a review-queue item. A person's decision
/// then releases it, and it posts exactly once.
#[tokio::test]
async fn default_preset_holds_direct_writes_until_a_person_decides() {
    let Some(fx) = sup::sme_support::fixture("adr11-held").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let payload = sup::journal_payload("1200", "4000", "25.0000");

    for origin in [Origin::Rest, Origin::Mcp] {
        let out = act_gate::submit_journal(
            &fx.harness.registry,
            &ctx,
            "submit_journal_entry",
            &payload,
            None,
            origin,
        )
        .await
        .unwrap();
        assert_eq!(out.verdict, ActVerdict::Held, "{origin:?}: {out:?}");
        assert!(out
            .error
            .as_deref()
            .unwrap_or("")
            .starts_with("held_for_review"));
        assert!(out.policy_decision_id.is_some());
        assert_eq!(
            journals_written(&fx).await,
            0,
            "{origin:?} posted unreviewed"
        );
    }
    // Both attempts carry the same intent: one approval, still REQUESTED, with
    // one open item in the review queue.
    assert_eq!(count_rows(&fx, "work_items", "status = 'OPEN'").await, 1);
    assert_eq!(count_rows(&fx, "approvals", "state = 'REQUESTED'").await, 1);
    // One recorded decision per channel (the channel is part of the input).
    assert_eq!(
        count_rows(&fx, "policy_decisions", "outcome = 'REQUIRE_APPROVAL'").await,
        2
    );
    assert_eq!(count_rows(&fx, "approval_steps", "true").await, 0);

    // A person decides it; only then does the write execute, once.
    let fctx = owner_fctx(&fx, &ctx).await;
    let approval_id: Uuid = sup::query_value(
        &fx,
        format!(
            "SELECT approval_id::text AS v FROM {} LIMIT 1",
            fx.tenant.table("approvals")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let decided = workflow_service::decide_approval(
        &fx.harness.registry,
        &fctx,
        "adr11-decide",
        approval_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .unwrap();
    assert!(matches!(
        decided,
        core_lib::finance::commands::uow::Execution::Committed { .. }
    ));
    let intent = grounding::journal_intent_for(
        &fx.harness.registry,
        &fctx,
        "submit_journal_entry",
        &payload,
    )
    .await
    .unwrap();
    let posted = grounding::execute(
        &fx.harness.registry,
        &fctx,
        approval_id,
        "adr11-post",
        &intent,
    )
    .await
    .unwrap();
    assert!(matches!(
        BridgedOutcome::from_execution(posted),
        BridgedOutcome::Committed { .. }
    ));
    assert_eq!(journals_written(&fx).await, 1);
}

/// "Routine on its own": a small in-period journal posts without anyone
/// clicking, and the approval's decider of record is the policy decision, not
/// the principal that asked.
#[tokio::test]
async fn routine_preset_allows_small_writes_decided_by_the_policy() {
    let Some(fx) = sup::sme_support::fixture("adr11-allow").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, presets::routine_on_its_own("100.0000", "USD").unwrap()).await;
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
    assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
    assert_eq!(journals_written(&fx).await, 1);
    let decision = out.policy_decision_id.expect("decision recorded");
    assert_eq!(
        count_rows(
            &fx,
            "policy_decisions",
            &format!("decision_id = '{decision}' AND outcome = 'ALLOW'")
        )
        .await,
        1
    );
    // The step that approved it is the policy's, not a person's.
    let approval_id = out.approval_id.unwrap();
    assert_eq!(
        count_rows(
            &fx,
            "approval_steps",
            &format!(
                "approval_id = '{approval_id}' AND actor->>'kind' = 'POLICY' \
                 AND actor->>'decision_id' = '{decision}'"
            )
        )
        .await,
        1
    );
    assert_eq!(
        approval_state(&fx, approval_id).await.as_deref(),
        Some("APPROVED")
    );
    assert_eq!(
        count_rows(
            &fx,
            "approvals",
            &format!("approval_id = '{approval_id}' AND consumed_command_id IS NOT NULL")
        )
        .await,
        1,
        "the approval must be consumed by the posting command"
    );
}

/// Over the cap the same preset holds the write for a person.
#[tokio::test]
async fn routine_preset_holds_writes_over_the_cap() {
    let Some(fx) = sup::sme_support::fixture("adr11-overcap").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, presets::routine_on_its_own("100.0000", "USD").unwrap()).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let out = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "500.0000"),
        None,
        Origin::Mcp,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Held, "{out:?}");
    assert_eq!(journals_written(&fx).await, 0);
}

/// A write into a period that is not open is refused by policy, with the rule
/// that refused it, and no approval is minted. A person's click cannot override
/// a DENY.
#[tokio::test]
async fn closed_period_is_denied_even_with_a_person_click() {
    let Some(fx) = sup::sme_support::fixture("adr11-deny").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, presets::routine_on_its_own("100.0000", "USD").unwrap()).await;
    sup::exec_sql(
        &fx,
        format!(
            "UPDATE {} SET state = 'CLOSED'",
            fx.tenant.table("fiscal_periods")
        ),
    )
    .await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    for origin in [Origin::Rest, Origin::Human] {
        let out = act_gate::submit_journal(
            &fx.harness.registry,
            &ctx,
            "submit_journal_entry",
            &sup::journal_payload("1200", "4000", "25.0000"),
            None,
            origin,
        )
        .await
        .unwrap();
        assert_eq!(out.verdict, ActVerdict::Denied, "{origin:?}: {out:?}");
        assert!(
            out.error
                .as_deref()
                .unwrap_or("")
                .contains(presets::RULE_CLOSED_PERIOD),
            "{:?}",
            out.error
        );
        assert!(
            out.approval_id.is_none(),
            "a denied write minted an approval"
        );
    }
    assert_eq!(journals_written(&fx).await, 0);
    assert_eq!(count_rows(&fx, "approvals", "true").await, 0);
}

/// A person who is not an eligible approver (separation of duties, with more
/// than one eligible person in the workspace) cannot release their own request
/// by clicking: it stays held for someone who can.
#[tokio::test]
async fn click_by_the_requester_is_held_when_the_policy_demands_another_approver() {
    let Some(fx) = sup::sme_support::fixture("adr11-sod").await else {
        return;
    };
    sup::activate(&fx).await;
    let _second = sup::member_user(&fx, "COMPANY_OWNER", sup::OWNER_SCOPES).await;
    install_policy(
        &fx,
        NewPolicySet {
            name: "default".to_string(),
            description: None,
            default_effect: core_lib::finance::workflow::types::PolicyEffect::RequireApproval,
            rules: vec![core_lib::finance::workflow::types::NewPolicyRule {
                rule_key: "four-eyes".to_string(),
                name: "A second person must approve".to_string(),
                ordinal: 1,
                effect: core_lib::finance::workflow::types::PolicyEffect::RequireApproval,
                condition: json!([{"op": "command_in", "values": ["journal.post"]}]),
                approval_spec: Some(json!({
                    "kind": "any_member",
                    "quorum": 1,
                    "sod": "requester_neq_approver"
                })),
            }],
            activate: true,
        },
    )
    .await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let out = act_gate::submit_journal(
        &fx.harness.registry,
        &ctx,
        "submit_journal_entry",
        &sup::journal_payload("1200", "4000", "25.0000"),
        Some(Uuid::new_v4()),
        Origin::Human,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Held, "{out:?}");
    assert_eq!(journals_written(&fx).await, 0);
    assert_eq!(
        approval_state(&fx, out.approval_id.unwrap())
            .await
            .as_deref(),
        Some("REQUESTED")
    );
}

/// The evaluator's new fact conditions (ADR-0011 §2): exact decimals, string
/// sets, and UNKNOWN (never a grant) for a missing or unparseable fact.
#[tokio::test]
async fn fact_conditions_are_exact_and_unknown_never_grants() {
    use core_lib::finance::workflow::policy;
    use core_lib::finance::workflow::types::{PolicyEffect, PolicyInput, PolicyRuleRow};

    let Some(fx) = sup::sme_support::fixture("adr11-facts").await else {
        return;
    };
    let rule = |effect: PolicyEffect, condition: serde_json::Value| PolicyRuleRow {
        rule_id: Uuid::new_v4(),
        policy_set_id: Uuid::new_v4(),
        ordinal: 1,
        effect,
        rule_key: "r".to_string(),
        name: "r".to_string(),
        condition,
        approval_spec: None,
        created_at: None,
    };
    let input = |facts: serde_json::Value| PolicyInput {
        command_type: "journal.post".to_string(),
        contract_version: 1,
        book_id: None,
        target: None,
        payload_digest: "0".repeat(64),
        facts,
    };
    let eval = |effect: PolicyEffect, cond: serde_json::Value, facts: serde_json::Value| {
        policy::evaluate(
            &[rule(effect, cond)],
            PolicyEffect::RequireApproval,
            &fx.owner_ctx,
            &input(facts),
        )
        .outcome
    };
    let gte = json!([{"op": "fact_gte", "path": "extraction_confidence", "value": "0.9500"}]);
    let lte = json!([{"op": "fact_lte", "path": "extraction_confidence", "value": "0.9500"}]);
    let inn = json!([{"op": "fact_in", "path": "agent_channel", "values": ["CHAT", "TRIGGER"]}]);

    // Exact decimal boundary: equal passes both directions, one ten-thousandth
    // away does not.
    assert_eq!(
        eval(
            PolicyEffect::Allow,
            gte.clone(),
            json!({"extraction_confidence": "0.9500"})
        ),
        PolicyEffect::Allow
    );
    assert_eq!(
        eval(
            PolicyEffect::Allow,
            gte.clone(),
            json!({"extraction_confidence": "0.9499"})
        ),
        PolicyEffect::RequireApproval
    );
    assert_eq!(
        eval(
            PolicyEffect::Deny,
            lte.clone(),
            json!({"extraction_confidence": "0.9501"})
        ),
        PolicyEffect::RequireApproval
    );
    assert_eq!(
        eval(
            PolicyEffect::Deny,
            lte,
            json!({"extraction_confidence": "0.9500"})
        ),
        PolicyEffect::Deny
    );
    // Missing or unparseable facts are UNKNOWN: an ALLOW rule never fires, and
    // the outcome is capped at review.
    for facts in [
        json!({}),
        json!({"extraction_confidence": "high"}),
        json!({"extraction_confidence": null}),
    ] {
        assert_eq!(
            eval(PolicyEffect::Allow, gte.clone(), facts),
            PolicyEffect::RequireApproval
        );
    }
    // Set membership.
    assert_eq!(
        eval(
            PolicyEffect::Allow,
            inn.clone(),
            json!({"agent_channel": "TRIGGER"})
        ),
        PolicyEffect::Allow
    );
    assert_eq!(
        eval(
            PolicyEffect::Allow,
            inn.clone(),
            json!({"agent_channel": "REST"})
        ),
        PolicyEffect::RequireApproval
    );
    assert_eq!(
        eval(PolicyEffect::Allow, inn, json!({})),
        PolicyEffect::RequireApproval
    );
}
