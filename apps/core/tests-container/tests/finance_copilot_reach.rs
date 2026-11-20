//! Phase 2b PR-B: the generic gated submit (`act_gate::submit_command`) and the
//! fail-closed `ActGrant`, proven on `commercial.document.draft` through a
//! test-only tool. The real slice-1 tools arrive in PR-E; nothing here is
//! reachable by a model.
//!
//! Proofs: ALLOW executes once under a grant decided by the policy; the
//! approval is consumed in the write's own transaction; a retried durable
//! dispatch answers from its receipt even after the policy changed; the default
//! preset holds without a click and a person's click releases it; the grant
//! refuses a service that runs a different command or a second command; a
//! write whose facts moved after staging is refused as stale; an op that is not
//! OFFERED in the decision table cannot be staged.

mod common;
mod finance_harness;

#[allow(clippy::duplicate_mod)]
#[path = "finance_copilot_support.rs"]
mod sup;

use std::sync::atomic::{AtomicU32, Ordering};

use core_lib::copilot::conversations::runner::{RunnerEngine, StartError};
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::{event, Run, RunMode, RunStatus};
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::ResolvedExecutionContext;
use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::copilot::act_gate::{self, ActVerdict, Origin};
use core_lib::finance::copilot::reach::tool::BoxFut;
use core_lib::finance::copilot::reach::{
    stage::stage, ReachBinding, ReachError, ReachTool, ToolFacts, Undo,
};
use core_lib::finance::workflow::service as workflow_service;
use core_lib::finance::workflow::types::{NewPolicyRule, NewPolicySet, PolicyEffect};
use rig::completion::AssistantContent;
use serde_json::{json, Value};
use uuid::Uuid;

const BINDING: ReachBinding = ReachBinding {
    profile_id: "agent.ar_specialist",
    mode: RunMode::Act,
};

/// How the test tool misbehaves in `exec`.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Honest,
    /// Runs a DIFFERENT command under the grant.
    WrongCommand,
    /// Runs the right command twice under one grant.
    Twice,
    /// Runs the right command with a party that does not exist, so the domain
    /// handler fails.
    FailingDomain,
}

struct TestDraftTool {
    mode: Mode,
    /// Added to the amount fact on every read, to simulate the world moving.
    drift: AtomicU32,
    party_id: Uuid,
    op: &'static str,
    /// Return facts with no amount (a bug the framework must refuse).
    drop_amount: bool,
    /// Return a bound source version while declaring no `observe` hook.
    with_source: bool,
}

impl TestDraftTool {
    fn leak(mode: Mode, party_id: Uuid) -> &'static TestDraftTool {
        Box::leak(Box::new(TestDraftTool {
            mode,
            drift: AtomicU32::new(0),
            party_id,
            op: "commercial.document.draft",
            drop_amount: false,
            with_source: false,
        }))
    }

    fn leak_with(party_id: Uuid, drop_amount: bool, with_source: bool) -> &'static TestDraftTool {
        Box::leak(Box::new(TestDraftTool {
            mode: Mode::Honest,
            drift: AtomicU32::new(0),
            party_id,
            op: "commercial.document.draft",
            drop_amount,
            with_source,
        }))
    }
}

fn spec_from(payload: &Value, party: Uuid, book: Uuid) -> dty::DraftSpec {
    dty::DraftSpec {
        tax: Default::default(),
        kind: dty::DocumentKind::Invoice,
        party_id: party,
        book_id: book,
        series_id: None,
        currency: "USD".into(),
        payment_terms_id: None,
        due_date: None,
        original_header_id: None,
        independent_credit_reason: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        memo: payload["memo"].as_str().unwrap_or_default().into(),
        source_channel: "API".into(),
        lines: vec![dty::DraftLineSpec {
            tax: Default::default(),
            catalog_item_id: None,
            description: "Consulting".into(),
            quantity: "1.00000000".into(),
            unit_price: payload["amount"].as_str().unwrap_or("0").into(),
            uom_code: None,
            discount_percent: None,
            tax_code: None,
            tax_mode: None,
            account_id: None,
            dimension_set_id: None,
            source_line_ref: None,
        }],
    }
}

impl ReachTool for TestDraftTool {
    fn name(&self) -> &'static str {
        "test.draft_invoice"
    }
    fn op(&self) -> &'static str {
        self.op
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["invoice:draft"]
    }
    fn undo(&self) -> Undo {
        Undo::CreationOnly
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["receivables"]
    }
    fn description(&self) -> &'static str {
        "Create a draft invoice (test tool)."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "memo": {"type": "string"},
                "amount": {"type": "string"}
            },
            "required": ["amount"],
            "additionalProperties": false
        })
    }
    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let obj = raw
            .as_object()
            .ok_or_else(|| ReachError::Invalid("arguments must be an object".into()))?;
        for key in obj.keys() {
            if !["memo", "amount"].contains(&key.as_str()) {
                return Err(ReachError::Invalid(format!("unknown field {key}")));
            }
        }
        let amount = obj
            .get("amount")
            .and_then(Value::as_str)
            .ok_or_else(|| ReachError::Invalid("amount is required".into()))?;
        let amount: rust_decimal::Decimal = amount
            .parse()
            .map_err(|_| ReachError::Invalid("amount is not a decimal".into()))?;
        Ok(json!({
            "memo": obj.get("memo").and_then(Value::as_str).unwrap_or(""),
            "amount": amount.normalize().to_string(),
        }))
    }
    fn facts<'a>(
        &'a self,
        _registry: &'a DbRegistry,
        _ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let base: rust_decimal::Decimal =
                payload["amount"].as_str().unwrap_or("0").parse().unwrap();
            let drift = rust_decimal::Decimal::from(self.drift.load(Ordering::SeqCst));
            Ok(ToolFacts {
                amount: (!self.drop_amount).then(|| format!("{:.4}", base + drift)),
                currency: Some("USD".into()),
                source: self
                    .with_source
                    .then(|| core_lib::finance::copilot::reach::tool::Source {
                        kind: "AR_OPEN_ITEM".into(),
                        id: "x".into(),
                        version: Some(3),
                    }),
                ..ToolFacts::default()
            })
        })
    }
    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let book = ctx.book_id().expect("book bound");
            let draft = |key: String| {
                let spec = spec_from(payload, self.party_id, book);
                async move {
                    docs::draft_document(registry, ctx, &key, spec)
                        .await
                        .map_err(|e| CommandError::forbidden(format!("{e:?}")))
                }
            };
            match self.mode {
                Mode::Honest => draft(idempotency_key.to_string()).await,
                Mode::FailingDomain => {
                    let mut spec = spec_from(payload, Uuid::new_v4(), book);
                    spec.party_id = Uuid::new_v4();
                    docs::draft_document(registry, ctx, idempotency_key, spec)
                        .await
                        .map_err(|e| CommandError::forbidden(format!("{e:?}")))
                }
                Mode::Twice => {
                    let first = draft(idempotency_key.to_string()).await?;
                    let _second = draft(format!("{idempotency_key}-again")).await?;
                    Ok(first)
                }
                Mode::WrongCommand => {
                    // A different registered command under this grant.
                    docs::discard_document(
                        registry,
                        ctx,
                        idempotency_key,
                        dty::DiscardSpec {
                            header_id: Uuid::new_v4(),
                            expected_version: 1,
                        },
                    )
                    .await
                    .map_err(|e| CommandError::forbidden(format!("{e:?}")))
                }
            }
        })
    }
}

async fn headers(fx: &sup::sme_support::Fx) -> i64 {
    sup::count_where(fx, "commercial_headers_v2", "memo = 'reach test'").await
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
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = exec;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
}

fn allow_drafts() -> NewPolicySet {
    NewPolicySet {
        name: "default".into(),
        description: None,
        default_effect: PolicyEffect::RequireApproval,
        rules: vec![NewPolicyRule {
            rule_key: "allow-drafts".into(),
            name: "Drafts up to 1000 on their own".into(),
            ordinal: 1,
            effect: PolicyEffect::Allow,
            condition: json!([
                {"op": "command_in", "values": ["commercial.document.draft"]},
                {"op": "amount_lte", "currency": "USD", "value": "1000.0000"},
                {"op": "fact_eq", "path": "agent_profile", "value": "agent.ar_specialist"}
            ]),
            approval_spec: None,
        }],
        activate: true,
    }
}

fn deny_everything() -> NewPolicySet {
    NewPolicySet {
        name: "default".into(),
        description: None,
        default_effect: PolicyEffect::Deny,
        rules: vec![],
        activate: true,
    }
}

async fn staged(
    fx: &sup::sme_support::Fx,
    tool: &'static TestDraftTool,
    amount: &str,
) -> core_lib::finance::copilot::reach::StagedWrite {
    let ctx = sup::owner_tctx(fx, sup::OWNER_SCOPES);
    stage(
        &fx.harness.registry,
        &ctx,
        &BINDING,
        tool,
        &json!({"memo": "reach test", "amount": amount}),
    )
    .await
    .expect("stage")
}

async fn approval_consumed(fx: &sup::sme_support::Fx, approval_id: Uuid) -> bool {
    sup::count_where(
        fx,
        "approvals",
        &format!("approval_id = '{approval_id}' AND consumed_command_id IS NOT NULL"),
    )
    .await
        == 1
}

/// ALLOW by policy: the draft is created once, the approval is decided by the
/// policy (not the principal) and consumed in the write's own transaction.
#[tokio::test]
async fn allow_executes_once_under_a_grant_decided_by_the_policy() {
    let Some(fx) = sup::sme_support::fixture("reach-allow").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, allow_drafts()).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let staged = staged(&fx, tool, "250").await;

    let out = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(Uuid::new_v4()),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
    assert_eq!(headers(&fx).await, 1);
    assert!(
        !out.business_ids.is_empty(),
        "no business ids on the result"
    );
    let approval_id = out.approval_id.expect("approval");
    assert!(
        approval_consumed(&fx, approval_id).await,
        "approval not consumed"
    );
    let decision = out.policy_decision_id.expect("decision");
    assert_eq!(
        sup::count_where(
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
}

/// A retried durable dispatch answers from its receipt, even after the policy
/// changed to deny everything: it is never judged against a changed world, and
/// never creates a second draft.
#[tokio::test]
async fn retry_replays_the_receipt_not_the_current_policy() {
    let Some(fx) = sup::sme_support::fixture("reach-replay").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, allow_drafts()).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let staged = staged(&fx, tool, "250").await;
    let exec_id = Uuid::new_v4();

    let first = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(exec_id),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(first.verdict, ActVerdict::Committed, "{first:?}");

    install_policy(&fx, deny_everything()).await;
    let again = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(exec_id),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(again.verdict, ActVerdict::Committed, "{again:?}");
    assert!(again.deduplicated, "replay not marked deduplicated");
    assert_eq!(headers(&fx).await, 1, "a retry created a second draft");

    // A genuinely new dispatch is judged by the new policy.
    let fresh = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(Uuid::new_v4()),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(fresh.verdict, ActVerdict::Denied, "{fresh:?}");
    assert_eq!(headers(&fx).await, 1);
}

/// On the default preset nothing runs without a person: a direct call is held
/// with a review item, and a person's click on a new dispatch executes it.
#[tokio::test]
async fn default_preset_holds_until_a_person_clicks() {
    let Some(fx) = sup::sme_support::fixture("reach-held").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let staged = staged(&fx, tool, "250").await;

    let held = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        None,
        Origin::Rest,
    )
    .await
    .unwrap();
    assert_eq!(held.verdict, ActVerdict::Held, "{held:?}");
    assert!(held.work_item_id.is_some());
    assert_eq!(headers(&fx).await, 0);

    let clicked = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(Uuid::new_v4()),
        Origin::Human,
    )
    .await
    .unwrap();
    assert_eq!(clicked.verdict, ActVerdict::Committed, "{clicked:?}");
    assert_eq!(headers(&fx).await, 1);
    assert!(approval_consumed(&fx, clicked.approval_id.unwrap()).await);
}

/// The grant refuses a service that runs a different registered command: the
/// receipt is a recorded denial, nothing is written, the approval is not spent.
#[tokio::test]
async fn grant_refuses_a_different_command() {
    let Some(fx) = sup::sme_support::fixture("reach-wrongcmd").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, allow_drafts()).await;
    let tool = TestDraftTool::leak(Mode::WrongCommand, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let staged = staged(&fx, tool, "250").await;

    let out = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(Uuid::new_v4()),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Denied, "{out:?}");
    assert!(
        out.error
            .as_deref()
            .unwrap_or("")
            .contains("grant_operation_mismatch"),
        "{:?}",
        out.error
    );
    assert_eq!(headers(&fx).await, 0);
    assert!(!approval_consumed(&fx, out.approval_id.expect("approval")).await);
}

/// A service that runs the right command twice under one grant: the first
/// commits and consumes the approval, the second is a recorded denial. One
/// draft exists.
#[tokio::test]
async fn grant_is_single_use() {
    let Some(fx) = sup::sme_support::fixture("reach-twice").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, allow_drafts()).await;
    let tool = TestDraftTool::leak(Mode::Twice, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let staged = staged(&fx, tool, "250").await;

    let exec_id = Uuid::new_v4();
    let out = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(exec_id),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
    assert_eq!(headers(&fx).await, 1, "the grant allowed a second write");
    // The second command was refused BY THE GRANT, as a recorded denial.
    assert_eq!(
        sup::count_where(
            &fx,
            "command_receipts",
            &format!(
                "idempotency_key = 'copilot-act:{exec_id}:post-again' AND state = 'DENIED' \
                 AND error_reason = 'grant_already_used'"
            )
        )
        .await,
        1
    );
}

/// If the facts the person saw are not the facts that hold now, the write is
/// refused as stale and nothing is written.
#[tokio::test]
async fn moved_facts_make_the_write_stale() {
    let Some(fx) = sup::sme_support::fixture("reach-stale").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, allow_drafts()).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let staged = staged(&fx, tool, "250").await;
    tool.drift.store(5, Ordering::SeqCst);

    let out = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(Uuid::new_v4()),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Failed, "{out:?}");
    assert!(
        out.error.as_deref().unwrap_or("").contains("preview_stale"),
        "{:?}",
        out.error
    );
    assert_eq!(headers(&fx).await, 0);
}

/// An operation that is not OFFERED in the decision table cannot even be staged,
/// whatever tool wraps it, and neither can the journal path's operation.
#[tokio::test]
async fn only_offered_operations_can_be_staged() {
    let Some(fx) = sup::sme_support::fixture("reach-offered").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    for op in [
        "commercial.document.issue",
        "journal.post",
        "payments.release",
        "workflow.approval.decide",
    ] {
        let tool: &'static TestDraftTool = Box::leak(Box::new(TestDraftTool {
            mode: Mode::Honest,
            drift: AtomicU32::new(0),
            party_id: fx.customer_id,
            op,
            drop_amount: false,
            with_source: false,
        }));
        let err = stage(
            &fx.harness.registry,
            &ctx,
            &BINDING,
            tool,
            &json!({"memo": "reach test", "amount": "1"}),
        )
        .await
        .expect_err(op);
        assert!(matches!(err, ReachError::Refused(_)), "{op}: {err:?}");
    }
    assert_eq!(headers(&fx).await, 0);
}

/// Staging rejects a float, an unknown field and a missing capability, and
/// writes nothing.
#[tokio::test]
async fn staging_rejects_bad_input_and_writes_nothing() {
    let Some(fx) = sup::sme_support::fixture("reach-badinput").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    for args in [
        json!({"memo": "reach test", "amount": 1.5}),
        json!({"memo": "reach test", "amount": "1", "kind": "CREDIT_NOTE"}),
    ] {
        let err = stage(&fx.harness.registry, &ctx, &BINDING, tool, &args)
            .await
            .expect_err("rejected");
        assert!(matches!(err, ReachError::Invalid(_)), "{err:?}");
    }
    assert_eq!(headers(&fx).await, 0);
}

/// A durable execution id reused for a DIFFERENT payload is an idempotency
/// conflict, never a replayed success of the first write.
#[tokio::test]
async fn reused_execution_id_with_another_payload_is_a_conflict() {
    let Some(fx) = sup::sme_support::fixture("reach-reuse").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, allow_drafts()).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let exec_id = Uuid::new_v4();

    let a = staged(&fx, tool, "250").await;
    let first = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &a,
        &BINDING,
        Some(exec_id),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(first.verdict, ActVerdict::Committed, "{first:?}");

    let b = staged(&fx, tool, "300").await;
    let second = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &b,
        &BINDING,
        Some(exec_id),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(second.verdict, ActVerdict::Failed, "{second:?}");
    assert!(
        second
            .error
            .as_deref()
            .unwrap_or("")
            .contains("IDEMPOTENCY_CONFLICT"),
        "{:?}",
        second.error
    );
    assert_eq!(headers(&fx).await, 1);
}

/// An amount-bearing tool that yields no amount is refused at staging: a
/// dropped fact would otherwise defeat every amount cap.
#[tokio::test]
async fn missing_amount_is_refused_not_dropped() {
    let Some(fx) = sup::sme_support::fixture("reach-noamount").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak_with(fx.customer_id, true, false);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let err = stage(
        &fx.harness.registry,
        &ctx,
        &BINDING,
        tool,
        &json!({"memo": "reach test", "amount": "250"}),
    )
    .await
    .expect_err("refused");
    assert!(matches!(err, ReachError::Invalid(_)), "{err:?}");
    assert_eq!(headers(&fx).await, 0);
}

/// A write bound to a resource version must observe it in its own transaction;
/// a tool that stamps a version but cannot observe it is refused.
#[tokio::test]
async fn a_bound_version_without_an_observer_is_refused() {
    let Some(fx) = sup::sme_support::fixture("reach-noobserve").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, allow_drafts()).await;
    let tool = TestDraftTool::leak_with(fx.customer_id, false, true);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let staged = staged(&fx, tool, "250").await;
    let out = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(Uuid::new_v4()),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert_eq!(out.verdict, ActVerdict::Denied, "{out:?}");
    assert!(
        out.error
            .as_deref()
            .unwrap_or("")
            .contains("does not observe"),
        "{:?}",
        out.error
    );
    assert_eq!(headers(&fx).await, 0);
}

/// A write whose domain handler fails does not commit, and its approval is
/// revoked so it cannot be replayed later.
#[tokio::test]
async fn a_failed_write_revokes_its_approval() {
    let Some(fx) = sup::sme_support::fixture("reach-fail").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, allow_drafts()).await;
    let tool = TestDraftTool::leak(Mode::FailingDomain, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let staged = staged(&fx, tool, "250").await;
    let out = act_gate::submit_command(
        &fx.harness.registry,
        &ctx,
        &staged,
        &BINDING,
        Some(Uuid::new_v4()),
        Origin::Trigger,
    )
    .await
    .unwrap();
    assert!(
        matches!(out.verdict, ActVerdict::Failed | ActVerdict::Denied),
        "{out:?}"
    );
    assert_eq!(headers(&fx).await, 0);
    let approval_id = out.approval_id.expect("approval");
    let state: Option<String> = sup::query_value(
        &fx,
        format!(
            "SELECT state::text AS v FROM {} WHERE approval_id = '{approval_id}'",
            fx.tenant.table("approvals")
        ),
    )
    .await;
    assert_eq!(
        state.as_deref(),
        Some("REVOKED"),
        "approval must not stay live"
    );
}

// ---------------------------------------------------------------------------
// PR-C: a profile-bound chat run stages, parks, approves and executes a reach
// write; nothing else can see or call a reach tool.
// ---------------------------------------------------------------------------

async fn reach_run(
    fx: &sup::sme_support::Fx,
    ctx: &core_lib::auth::TenantContext,
    script: Vec<AssistantContent>,
    profile: Option<&str>,
    mode: &str,
    tool: &'static TestDraftTool,
) -> Result<(RunnerEngine, Run), StartError> {
    let engine = sup::scripted_engine(fx, script)
        .await
        .with_reach_tools(vec![tool]);
    let convo = store::create_conversation(&fx.harness.registry, ctx, None)
        .await
        .unwrap();
    let mut request = sup::req(mode, "draft an invoice");
    request.profile = profile.map(str::to_string);
    let run = engine.start_run(ctx, convo.id, request).await?;
    Ok((engine, run))
}

fn reach_call(amount: &str) -> AssistantContent {
    AssistantContent::tool_call(
        "call-1",
        "test.draft_invoice",
        json!({"memo": "reach test", "amount": amount}),
    )
}

/// The full chat path: stage before parking, a person's click, the governed
/// gate and grant, and the real result handed back to the model.
#[tokio::test]
async fn a_profile_bound_run_stages_parks_and_executes_on_approval() {
    let Some(fx) = sup::sme_support::fixture("reach-run-ok").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (engine, run) = reach_run(
        &fx,
        &ctx,
        vec![reach_call("250.0"), AssistantContent::text("drafted.")],
        Some("agent.ar_specialist"),
        "act",
        tool,
    )
    .await
    .expect("run starts");
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    assert_eq!(run.profile.as_deref(), Some("agent.ar_specialist"));
    assert_eq!(headers(&fx).await, 0, "write before approval");

    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    // The NORMALISED payload is parked (250.0 -> 250), with the digest and facts
    // hash the click is bound to.
    assert_eq!(
        proposal.payload["amount"],
        json!("250"),
        "{:?}",
        proposal.payload
    );
    let target = proposal.target.clone().expect("target");
    assert!(
        target["bound_digest"]
            .as_str()
            .is_some_and(|d| d.len() == 64),
        "{target}"
    );
    assert!(target["facts_hash"].as_str().is_some(), "{target}");

    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let settled = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(settled.status, RunStatus::Completed, "{settled:?}");
    assert_eq!(headers(&fx).await, 1);
    let events = sup::run_events(&fx, &ctx, run.id).await;
    assert!(
        events.iter().any(|t| t == event::PROPOSAL_EXECUTED),
        "{events:?}"
    );
    let result = sup::tool_call_result(&fx, run.id, "test.draft_invoice")
        .await
        .expect("tool result");
    assert_eq!(result["status"]["success"], json!(true), "{result}");
}

/// If the facts changed between what the person saw and the click, the write is
/// refused as stale and the model is told to re-propose.
#[tokio::test]
async fn facts_that_moved_before_the_click_refuse_the_write() {
    let Some(fx) = sup::sme_support::fixture("reach-run-stale").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (engine, run) = reach_run(
        &fx,
        &ctx,
        vec![reach_call("250"), AssistantContent::text("done.")],
        Some("agent.ar_specialist"),
        "act",
        tool,
    )
    .await
    .unwrap();
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval, "{run:?}");
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");

    tool.drift.store(7, Ordering::SeqCst);
    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let _ = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(headers(&fx).await, 0, "a stale click wrote");
    let result = sup::tool_call_result(&fx, run.id, "test.draft_invoice")
        .await
        .expect("tool result");
    assert!(
        result.to_string().contains("preview_stale"),
        "the model must be told why: {result}"
    );
}

/// A run with no profile never sees a reach tool: the call is denied like an
/// unknown tool and nothing parks.
#[tokio::test]
async fn a_run_without_a_profile_has_no_reach_tools() {
    let Some(fx) = sup::sme_support::fixture("reach-run-noprofile").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (_engine, run) = reach_run(
        &fx,
        &ctx,
        vec![reach_call("250"), AssistantContent::text("could not.")],
        None,
        "act",
        tool,
    )
    .await
    .unwrap();
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed, "{run:?}");
    assert!(
        store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(headers(&fx).await, 0);
}

/// A profile from the wrong desk (payables) is not offered a receivables tool.
#[tokio::test]
async fn a_profile_outside_the_tool_group_is_not_offered_the_tool() {
    let Some(fx) = sup::sme_support::fixture("reach-run-group").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (_engine, run) = reach_run(
        &fx,
        &ctx,
        vec![reach_call("250"), AssistantContent::text("no.")],
        Some("agent.ap_specialist"),
        "act",
        tool,
    )
    .await
    .unwrap();
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed, "{run:?}");
    assert!(
        store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(headers(&fx).await, 0);
}

/// A profile must be declared, have a reach grant, and the run must be in act
/// mode; anything else is refused when the run starts.
#[tokio::test]
async fn invalid_profiles_are_refused_at_run_start() {
    let Some(fx) = sup::sme_support::fixture("reach-run-start").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    for (profile, mode) in [
        ("agent.nope", "act"),
        ("agent.controller_reviewer", "act"),
        ("agent.ar_specialist", "ask"),
        ("agent.ar_specialist", "analyze"),
    ] {
        let out = reach_run(
            &fx,
            &ctx,
            vec![AssistantContent::text("x")],
            Some(profile),
            mode,
            tool,
        )
        .await;
        assert!(
            matches!(out, Err(StartError::Invalid(_))),
            "{profile}/{mode}"
        );
    }
}

/// Bad arguments are refused inline at staging: no approval is spent and the
/// model can correct itself in the same run.
#[tokio::test]
async fn bad_arguments_are_refused_inline_without_parking() {
    let Some(fx) = sup::sme_support::fixture("reach-run-badargs").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let bad = AssistantContent::tool_call(
        "call-1",
        "test.draft_invoice",
        json!({"memo": "reach test", "amount": "1", "kind": "CREDIT_NOTE"}),
    );
    let (_engine, run) = reach_run(
        &fx,
        &ctx,
        vec![bad, AssistantContent::text("sorry.")],
        Some("agent.ar_specialist"),
        "act",
        tool,
    )
    .await
    .unwrap();
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed, "{run:?}");
    assert!(
        store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
            .await
            .unwrap()
            .is_none(),
        "a refused call parked"
    );
    assert_eq!(headers(&fx).await, 0);
}

/// Reach tools are not in the global tool list: REST `tools/invoke`, MCP and
/// the tool listings cannot see or call one.
#[tokio::test]
async fn reach_tools_are_invisible_to_rest_and_mcp() {
    let Some(fx) = sup::sme_support::fixture("reach-run-invisible").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    assert!(
        core_lib::copilot::tools::tool_specs()
            .iter()
            .all(|t| t.name != "test.draft_invoice"
                && !t.name.starts_with("ar.")
                && !t.name.starts_with("ap.")),
        "a reach name leaked into the global tool list"
    );
    let listed = core_lib::copilot::capabilities::invocable_for(&fx.harness.registry, &ctx).await;
    assert!(listed.iter().all(|t| t.name != "test.draft_invoice"));
    let out = core_lib::copilot::tools::invoke(
        &fx.harness.registry,
        &ctx,
        "test.draft_invoice",
        json!({"memo": "reach test", "amount": "250"}),
        None,
        None,
    )
    .await;
    assert!(
        matches!(out, Err(core_lib::copilot::tools::ToolError::Unknown(_))),
        "{out:?}"
    );
    assert_eq!(headers(&fx).await, 0);
}

/// A redispatch of an execution that already recorded its outcome (crash
/// recovery) answers from the receipt, even though the world the write changed
/// no longer matches what was parked.
#[tokio::test]
async fn a_redispatch_after_the_write_landed_replays_the_receipt() {
    let Some(fx) = sup::sme_support::fixture("reach-run-redispatch").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (engine, run) = reach_run(
        &fx,
        &ctx,
        vec![reach_call("250"), AssistantContent::text("drafted.")],
        Some("agent.ar_specialist"),
        "act",
        tool,
    )
    .await
    .unwrap();
    let run = sup::settle(&fx, &ctx, run.id).await;
    let proposal = store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal");
    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let _ = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(headers(&fx).await, 1);

    // The world moves (the write changed it); the recovery redispatch uses the
    // same execution id (= the proposal id) and the parked binding.
    tool.drift.store(9, Ordering::SeqCst);
    let parked = core_lib::copilot::tools::ParkedBinding::from_target(proposal.target.as_ref());
    let binding = ReachBinding {
        profile_id: "agent.ar_specialist",
        mode: RunMode::Act,
    };
    let again = core_lib::copilot::tools::invoke_reach(
        &fx.harness.registry,
        &ctx,
        tool,
        &binding,
        proposal.payload.clone(),
        parked.as_ref(),
        proposal.id,
        core_lib::finance::copilot::act_gate::Origin::Human,
    )
    .await
    .unwrap();
    assert_eq!(
        again.outcome(),
        core_lib::copilot::tools::EffectOutcome::Succeeded,
        "{again:?}"
    );
    assert!(again.deduplicated, "{again:?}");
    assert_eq!(headers(&fx).await, 1, "a redispatch wrote again");
}

/// A write the workspace policy would refuse is refused at staging: the model
/// is told in a reason class and no approval click is spent.
#[tokio::test]
async fn a_policy_deny_is_refused_before_a_person_is_asked() {
    let Some(fx) = sup::sme_support::fixture("reach-run-deny").await else {
        return;
    };
    sup::activate(&fx).await;
    install_policy(&fx, deny_everything()).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let (_engine, run) = reach_run(
        &fx,
        &ctx,
        vec![reach_call("250"), AssistantContent::text("refused.")],
        Some("agent.ar_specialist"),
        "act",
        tool,
    )
    .await
    .unwrap();
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed, "{run:?}");
    assert!(
        store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
            .await
            .unwrap()
            .is_none(),
        "a denied write asked a person to click"
    );
    assert_eq!(headers(&fx).await, 0);
}

/// A caller whose own scope does not allow the write is never offered the tool.
#[tokio::test]
async fn a_caller_without_the_write_scope_is_not_offered_the_tool() {
    let Some(fx) = sup::sme_support::fixture("reach-run-scope").await else {
        return;
    };
    sup::activate(&fx).await;
    let tool = TestDraftTool::leak(Mode::Honest, fx.customer_id);
    let ctx = sup::owner_tctx(&fx, &["ledger:read", "copilot:write"]);
    let (_engine, run) = reach_run(
        &fx,
        &ctx,
        vec![reach_call("250"), AssistantContent::text("no.")],
        Some("agent.ar_specialist"),
        "act",
        tool,
    )
    .await
    .unwrap();
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed, "{run:?}");
    assert!(
        store::pending_proposal_for_run(&fx.harness.registry, &ctx, run.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(headers(&fx).await, 0);
}
