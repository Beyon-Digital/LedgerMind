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
use core_lib::finance::copilot::act_gate::{self, ActVerdict};
use core_lib::finance::copilot::grounding::{self, BridgedOutcome, ProposalRequest};
use core_lib::finance::workflow::service as workflow_service;
use core_lib::finance::workflow::types::ApprovalStepDecision;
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
