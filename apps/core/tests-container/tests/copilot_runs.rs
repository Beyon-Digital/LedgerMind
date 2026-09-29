//! Durable Copilot run engine integration (Task 7A properties) against a
//! live container: ordered+gap-free run events, tool-effect gating to
//! write proposals, approval exactly-once + resume, rejection, cancel,
//! idempotent run creation, read-tool audit, and owner scoping.
//!
//! Scripted `TestCompletionModel`s drive the provider seam — no network.

mod common;

use common::{create_database, settings_for, start_postgres};
use core_lib::accounting::{self, AccountSpec};
use core_lib::auth::TenantContext;
use core_lib::copilot::conversations::fanout::Fanout;
use core_lib::copilot::conversations::runner::{ResolveError, RunnerEngine, StartRunRequest};
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::*;
use rig::completion::AssistantContent;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::json;
use std::sync::Arc;

struct Fixture {
    _container: testcontainers::ContainerAsync<testcontainers_modules::postgres::Postgres>,
    registry: Arc<core_lib::db::DbRegistry>,
    tenant: uuid::Uuid,
    schema: String,
}

async fn setup(name: &'static str) -> Fixture {
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    let catalog_db = format!("{name}_global_catalog");
    let pool_db = format!("{name}_tenant_pool");
    create_database(&base_url, &catalog_db).await;
    create_database(&base_url, &pool_db).await;
    let settings = settings_for(&host, port, &catalog_db, &pool_db);
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    let bootstrap = core_lib::db::bootstrap(&registry).await.expect("bootstrap");
    assert!(bootstrap.success);

    let tenant = uuid::Uuid::new_v4();
    ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant}', 'Runs Tenant', 'STARTUP_POOL', '{name}_tenant')"
        ),
    )
    .await
    .unwrap();
    let provisioned =
        core_lib::db::provision_startup_pool_tenant(&registry, tenant, &format!("{name}_tenant"))
            .await
            .unwrap();
    assert!(provisioned.success);

    Fixture {
        _container,
        registry,
        tenant,
        schema: format!("{name}_tenant"),
    }
}

impl Fixture {
    fn ctx(&self, scopes: &[&str]) -> TenantContext {
        TenantContext {
            user_id: "11111111-1111-1111-1111-111111111111".to_string(),
            tenant_id: self.tenant.to_string(),
            schema_name: self.schema.clone(),
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
        }
    }

    /// A different user in the same tenant — owner-ACL negative probe.
    fn other_ctx(&self, scopes: &[&str]) -> TenantContext {
        TenantContext {
            user_id: "22222222-2222-2222-2222-222222222222".to_string(),
            ..self.ctx(scopes)
        }
    }

    async fn count(&self, table: &str) -> i64 {
        let dedicated = self
            .registry
            .dedicated_tenant_pool_connection()
            .await
            .unwrap();
        let row = dedicated
            .query_one(Statement::from_string(
                DbBackend::Postgres,
                format!(
                    "SELECT count(*)::text AS n FROM \"{}\".{table}",
                    self.schema
                ),
            ))
            .await
            .unwrap()
            .expect("count row");
        row.try_get::<String>("", "n").unwrap().parse().unwrap()
    }
}

/// Scripted LM → engine. `responses` are replayed in order; more can be
/// pushed while a run awaits approval (the model handle stays live).
async fn scripted_engine(
    registry: &Arc<core_lib::db::DbRegistry>,
    responses: Vec<AssistantContent>,
) -> (RunnerEngine, dsir::TestCompletionModel) {
    let model = dsir::TestCompletionModel::new(responses);
    let model_handle = model.clone();
    let lm = dsir::LM::builder()
        .base_url("http://127.0.0.1:9".to_string())
        .api_key("unused".to_string())
        .build()
        .await
        .expect("base lm")
        .with_client(dsir::LMClient::Test(model))
        .await
        .expect("scripted lm");
    (
        RunnerEngine::new(Arc::clone(registry), None, Fanout::default()).with_lm(lm),
        model_handle,
    )
}

fn request(message: &str) -> StartRunRequest {
    StartRunRequest {
        message: message.to_string(),
        mode: None,
        model_id: None,
        context_refs: None,
        attachment_ids: None,
        idempotency_key: None,
        step_budget: None,
        tool_call_budget: None,
        token_budget: None,
    }
}

fn act_request(message: &str) -> StartRunRequest {
    StartRunRequest {
        mode: Some("act".to_string()),
        ..request(message)
    }
}

/// Poll the run row until it lands in a stable state (or a timeout trips).
async fn settle(
    registry: &Arc<core_lib::db::DbRegistry>,
    ctx: &TenantContext,
    run_id: uuid::Uuid,
) -> Run {
    for _ in 0..200 {
        let run = store::get_run(registry, ctx, run_id).await.unwrap();
        if matches!(
            run.status,
            RunStatus::Completed
                | RunStatus::Failed
                | RunStatus::Cancelled
                | RunStatus::AwaitingApproval
        ) {
            return run;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("run {run_id} never settled")
}

// Validates: ordered, gap-free events; completion persists the assistant
// message; replay honors after_sequence.
#[tokio::test]
async fn text_run_completes_with_ordered_events() {
    let fx = setup("cpr_text").await;
    let ctx = fx.ctx(&["copilot:write", "ledger:read"]);
    let (engine, _model) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::text("The trial balance balances.")],
    )
    .await;

    let convo = store::create_conversation(&fx.registry, &ctx, Some("t"))
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, request("check my books"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);

    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 100)
        .await
        .unwrap();
    // strictly 1..=n ascending — no gaps, no dupes
    for (i, e) in events.iter().enumerate() {
        assert_eq!(e.sequence, (i + 1) as i64, "gap at event {i}");
    }
    assert_eq!(events[0].event_type, event::RUN_STARTED);
    assert_eq!(events.last().unwrap().event_type, event::RUN_COMPLETED);
    assert!(events
        .iter()
        .any(|e| e.event_type == event::MESSAGE_COMPLETED));

    // after_sequence replay picks up only the tail
    let tail = store::events_after(&fx.registry, &ctx, run.id, 2, 100)
        .await
        .unwrap();
    assert_eq!(tail.len(), events.len() - 2);
    assert_eq!(tail[0].sequence, 3);

    // assistant text persisted as a durable message
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 50)
        .await
        .unwrap();
    let assistant = messages
        .iter()
        .find(|m| m.role == "assistant")
        .expect("assistant message persisted");
    assert_eq!(
        assistant.content.get("text").unwrap(),
        "The trial balance balances."
    );
}

// Validates: mutation tools never execute mid-run — they persist a pending
// WriteProposal and park the run; approval re-checks scope, executes
// exactly once under concurrency, then resumes to completion.
#[tokio::test]
async fn mutation_tool_gates_through_proposal_and_resumes_on_approval() {
    let fx = setup("cpr_mut").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);

    // A real account exists for the tax code component's FK check.
    accounting::upsert_account(
        &fx.registry,
        &ctx,
        &AccountSpec {
            account_number: "2200".to_string(),
            account_name: "Tax Payable".to_string(),
            account_type: "LIABILITY".to_string(),
            is_active: None,
        },
    )
    .await
    .unwrap();

    let (engine, model) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "GST18", "name": "GST 18%", "jurisdiction": "IN",
                "inclusive": false,
                "components": [{"name": "GST", "rate": "18", "account_number": "2200"}]
            }),
        )],
    )
    .await;

    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, act_request("add GST 18%"))
        .await
        .unwrap();

    // Parked: awaiting approval, mutation NOT applied yet.
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval);
    assert_eq!(fx.count("tax_codes").await, 0, "no write before approval");

    let proposal = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("pending proposal exists");
    assert_eq!(proposal.status, ProposalStatus::Pending);
    assert_eq!(proposal.tool, "create_tax_code");

    // Script the post-approval continuation, then approve twice
    // concurrently — exactly one wins.
    model.push_response(AssistantContent::text("GST 18% created."));
    let (a, b) = tokio::join!(
        engine.resolve_proposal(&ctx, proposal.id, true),
        engine.resolve_proposal(&ctx, proposal.id, true),
    );
    let wins = [a.is_ok(), b.is_ok()].iter().filter(|w| **w).count();
    assert_eq!(wins, 1, "exactly one approval succeeds");
    let loser = if a.is_err() { a } else { b };
    assert!(matches!(loser.unwrap_err(), ResolveError::Stale));

    // Run resumes and completes; the write applied exactly once.
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(fx.count("tax_codes").await, 1);
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Executed);
}

// Validates: rejection resolves the proposal, writes nothing, and resumes
// the run so the model can respond.
#[tokio::test]
async fn rejected_proposal_writes_nothing_and_completes() {
    let fx = setup("cpr_rej").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write"]);
    let (engine, model) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "X1", "name": "X", "jurisdiction": "IN", "inclusive": false,
                "components": [{"name": "X", "rate": "5", "account_number": "9999"}]
            }),
        )],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, act_request("add tax"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval);

    let proposal = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
        .await
        .unwrap()
        .unwrap();
    model.push_response(AssistantContent::text("Understood — skipped."));
    engine
        .resolve_proposal(&ctx, proposal.id, false)
        .await
        .unwrap();

    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(fx.count("tax_codes").await, 0);
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Rejected);
}

// Validates: read tools execute inline, write TOOL_INVOKED audit rows, and
// return results into the durable transcript.
#[tokio::test]
async fn read_tool_executes_inline_and_audits() {
    let fx = setup("cpr_read").await;
    let ctx = fx.ctx(&["copilot:write", "ledger:read"]);
    let (engine, _model) = scripted_engine(
        &fx.registry,
        vec![
            AssistantContent::tool_call(
                "call-1",
                "trial_balance",
                json!({"start": "2026-01-01", "end": "2026-12-31"}),
            ),
            AssistantContent::text("Trial balance is empty."),
        ],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, request("trial balance?"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(fx.count("ai_action_audit").await, 1, "TOOL_INVOKED audited");
    // the tool result is a persisted message for durable resume context
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 50)
        .await
        .unwrap();
    assert!(messages
        .iter()
        .any(|m| { m.content.get("type").and_then(|t| t.as_str()) == Some("tool_result") }));
}

// Validates: same idempotency key returns the original run (no dup rows).
#[tokio::test]
async fn run_creation_is_idempotent_on_key() {
    let fx = setup("cpr_idem").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let (engine, _m) = scripted_engine(&fx.registry, vec![AssistantContent::text("ok")]).await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let mut req = request("hi");
    req.idempotency_key = Some("key-1".to_string());
    let first = engine.start_run(&ctx, convo.id, req).await.unwrap();
    let mut retry = request("hi");
    retry.idempotency_key = Some("key-1".to_string());
    let second = engine.start_run(&ctx, convo.id, retry).await.unwrap();
    assert_eq!(first.id, second.id);
    // An idempotent retry must not duplicate the initiating user message —
    // run+message share one commit point.
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 50)
        .await
        .unwrap();
    assert_eq!(
        messages.iter().filter(|m| m.role == "user").count(),
        1,
        "retry appended a duplicate user message"
    );
}

// Validates: in a non-act mode a write tool is not even stageable — the
// model gets a visible denial, no proposal is persisted, and the run can
// still finish on the scripted text reply.
#[tokio::test]
async fn ask_mode_denies_write_tool_calls() {
    let fx = setup("cpr_askdeny").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![
            AssistantContent::tool_call(
                "call-1",
                "create_tax_code",
                json!({
                    "code": "G18", "name": "GST", "jurisdiction": "IN",
                    "inclusive": false,
                    "components": [{"name": "GST", "rate": "18", "account_number": "2200"}]
                }),
            ),
            AssistantContent::text("I can't stage writes in ask mode."),
        ],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, request("add GST 18%"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(fx.count("ai_write_proposals").await, 0, "no write staged");
    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 100)
        .await
        .unwrap();
    assert!(events.iter().any(|e| e.event_type == event::TOOL_DENIED));
}

// Validates: cancel-vs-approve — once a run is cancelled its pending
// proposals are stale in the same commit and can never be resolved.
#[tokio::test]
async fn cancelled_run_stales_pending_proposals() {
    let fx = setup("cpr_canprop").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "G18", "name": "GST", "jurisdiction": "IN",
                "inclusive": false,
                "components": [{"name": "GST", "rate": "18", "account_number": "2200"}]
            }),
        )],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, act_request("add GST"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval);
    let proposal = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
        .await
        .unwrap()
        .unwrap();

    let (cancelled, cancel_event) = store::cancel_run(&fx.registry, &ctx, run.id)
        .await
        .unwrap()
        .expect("cancel landed");
    assert_eq!(cancelled.status, RunStatus::Cancelled);
    // The terminal event lands in the same commit — SSE subscribers can
    // close even though no worker was running.
    assert_eq!(cancel_event.event_type, event::RUN_CANCELLED);
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Stale);
    let outcome = engine.resolve_proposal(&ctx, proposal.id, true).await;
    assert!(matches!(outcome, Err(ResolveError::Stale)));
}

// Validates: cancellation lands a terminal state and blocks further work.
#[tokio::test]
async fn cancelled_run_is_terminal() {
    let fx = setup("cpr_cancel").await;
    let ctx = fx.ctx(&["copilot:write"]);
    // Empty script: provider fails → run fails — but we cancel BEFORE
    // executing so the run never starts.
    let (engine, _m) = scripted_engine(&fx.registry, vec![]).await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, request("later"))
        .await
        .unwrap();
    // start_run spawns execution — cancel immediately; whichever lands
    // last, the run must end terminal.
    let _ = store::cancel_run(&fx.registry, &ctx, run.id).await;
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert!(run.status.is_terminal());
    // a second cancel is a no-op (terminal rows are immutable)
    let again = store::cancel_run(&fx.registry, &ctx, run.id).await.unwrap();
    assert!(again.is_none());
}

// Validates: a conversation is invisible to a different owner.
#[tokio::test]
async fn conversations_are_owner_scoped() {
    let fx = setup("cpr_owner").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let other = fx.other_ctx(&["copilot:write"]);
    let convo = store::create_conversation(&fx.registry, &ctx, Some("mine"))
        .await
        .unwrap();
    assert!(store::get_conversation(&fx.registry, &other, convo.id)
        .await
        .is_err());
    assert!(store::list_conversations(&fx.registry, &other, 10, None)
        .await
        .unwrap()
        .is_empty());
    // runs + events enforce the same boundary through the conversation join
    assert!(store::events_after(&fx.registry, &other, convo.id, 0, 10)
        .await
        .unwrap()
        .is_empty());
}

// Validates: the step budget counts MODEL TURNS, not messages — a turn that
// emits tool-call and tool-result rows still consumes exactly one step.
#[tokio::test]
async fn steps_used_counts_model_turns_not_messages() {
    let fx = setup("cpr_steps").await;
    let ctx = fx.ctx(&["copilot:write", "ledger:read"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![
            AssistantContent::tool_call(
                "call-1",
                "trial_balance",
                json!({"start": "2026-01-01", "end": "2026-12-31"}),
            ),
            AssistantContent::text("done"),
        ],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, request("tb?"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    // Two model calls total — the tool_call turn produced 2 persisted
    // messages (call + result) yet counts once.
    assert_eq!(run.steps_used, 2, "one step per model turn");
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 50)
        .await
        .unwrap();
    assert!(messages.len() > run.steps_used as usize);
}

// Validates: an expired proposal can never be resolved — the CAS requires
// expires_at > NOW() and the row is marked `expired` for later readers.
#[tokio::test]
async fn expired_proposal_resolves_stale() {
    let fx = setup("cpr_expire").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "G18", "name": "GST", "jurisdiction": "IN",
                "inclusive": false,
                "components": [{"name": "GST", "rate": "18", "account_number": "2200"}]
            }),
        )],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, act_request("add GST"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval);
    let proposal = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
        .await
        .unwrap()
        .unwrap();

    // Age the proposal past its expiry directly, then try to approve.
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "UPDATE \"{}\".ai_write_proposals SET expires_at = NOW() - INTERVAL '1 hour' \
                 WHERE id = '{}'",
                fx.schema, proposal.id
            ),
        ))
        .await
        .unwrap();

    let outcome = engine.resolve_proposal(&ctx, proposal.id, true).await;
    assert!(matches!(outcome, Err(ResolveError::Stale)));
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Expired);
    assert_eq!(
        fx.count("tax_codes").await,
        0,
        "expired write never applied"
    );
}

// Validates: context_refs / attachment_ids must be JSON arrays — a caller
// passing an object must get a 400-class Invalid, not silent acceptance.
#[tokio::test]
async fn non_array_refs_are_rejected() {
    let fx = setup("cpr_refs").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let (engine, _m) = scripted_engine(&fx.registry, vec![]).await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let mut bad = request("hi");
    bad.context_refs = Some(json!({"account": "x"}));
    let outcome = engine.start_run(&ctx, convo.id, bad).await;
    assert!(matches!(
        outcome,
        Err(core_lib::copilot::conversations::runner::StartError::Invalid(_))
    ));
    let mut bad = request("hi");
    bad.attachment_ids = Some(json!("not-an-array"));
    let outcome = engine.start_run(&ctx, convo.id, bad).await;
    assert!(matches!(
        outcome,
        Err(core_lib::copilot::conversations::runner::StartError::Invalid(_))
    ));
}

// Validates: the expiry-mark on a stale resolve is owner-scoped — another
// user's resolve attempt on an expired proposal must NOT transition it; the
// owning user's attempt does.
#[tokio::test]
async fn expired_proposal_marks_only_for_owner() {
    let fx = setup("cpr_xexpire").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let other = fx.other_ctx(&["copilot:write", "tax:write", "tax:read"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "G21", "name": "GST", "jurisdiction": "IN",
                "inclusive": false,
                "components": [{"name": "GST", "rate": "21", "account_number": "2200"}]
            }),
        )],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, act_request("add GST"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval);
    let proposal = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
        .await
        .unwrap()
        .unwrap();

    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "UPDATE \"{}\".ai_write_proposals SET expires_at = NOW() - INTERVAL '1 hour' \
                 WHERE id = '{}'",
                fx.schema, proposal.id
            ),
        ))
        .await
        .unwrap();

    // A different owner's resolve must not mark the proposal expired.
    let outcome = engine.resolve_proposal(&other, proposal.id, true).await;
    assert!(outcome.is_err());
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(
        proposal.status,
        ProposalStatus::Pending,
        "cross-owner expiry never mutates the row"
    );

    // The actual owner's resolve marks it expired.
    let outcome = engine.resolve_proposal(&ctx, proposal.id, true).await;
    assert!(matches!(outcome, Err(ResolveError::Stale)));
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Expired);
}

// Validates: restart recovery is schema-wide but runs follow-up work under
// the run's OWN owner — a different user's request can trigger the sweep,
// and queued/awaiting rows belonging to another owner still resume.
#[tokio::test]
async fn recovery_resumes_stranded_work_under_its_owner() {
    let fx = setup("cpr_xrecover").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let other = fx.other_ctx(&["copilot:write"]);

    // A's run parks on a write approval.
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "G33", "name": "GST", "jurisdiction": "IN",
                "inclusive": false,
                "components": [{"name": "GST", "rate": "33", "account_number": "2200"}]
            }),
        )],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let parked = engine
        .start_run(&ctx, convo.id, act_request("add GST"))
        .await
        .unwrap();
    let parked = settle(&fx.registry, &ctx, parked.id).await;
    assert_eq!(parked.status, RunStatus::AwaitingApproval);
    let proposal = store::pending_proposal_for_run(&fx.registry, &ctx, parked.id)
        .await
        .unwrap()
        .unwrap();

    // A's second run sits queued, never started (inserted directly — no
    // engine spawn).
    let (queued_run, created) = store::create_run_and_message(
        &fx.registry,
        &ctx,
        convo.id,
        store::NewRun {
            mode: RunMode::Ask,
            provider_id: None,
            model_id: None,
            step_budget: 16,
            tool_call_budget: 8,
            token_budget: None,
            deadline: None,
            idempotency_key: None,
        },
        store::NewMessage {
            run_id: None,
            role: "user",
            content: json!({"type": "text", "text": "queued before crash"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap();
    assert!(created);

    // Simulate the crash: the proposal was claimed (approved) but never
    // settled, and both rows predate a NEW engine's boot.
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    for sql in [
        format!(
            "UPDATE \"{}\".ai_write_proposals SET status = 'approved', \
                 resolved_at = NOW() - INTERVAL '1 hour' WHERE id = '{}'",
            fx.schema, proposal.id
        ),
        format!(
            "UPDATE \"{}\".ai_runs SET started_at = NOW() - INTERVAL '1 hour', \
                 updated_at = NOW() - INTERVAL '1 hour' WHERE id IN ('{}', '{}')",
            fx.schema, parked.id, queued_run.id
        ),
    ] {
        dedicated
            .execute(Statement::from_string(DbBackend::Postgres, sql))
            .await
            .unwrap();
    }

    // A DIFFERENT user triggers the sweep on a fresh engine (fresh
    // booted_at, fresh `recovered` set).
    let (engine2, _m2) = scripted_engine(
        &fx.registry,
        vec![
            AssistantContent::text("resumed ok"),
            AssistantContent::text("queued ok"),
        ],
    )
    .await;
    engine2.recover_once(&other);
    // The parked run's current state is already "stable" per settle() —
    // wait until it moves past awaiting_approval to a terminal state.
    let mut parked = parked.clone();
    for _ in 0..200 {
        let r = store::get_run(&fx.registry, &ctx, parked.id).await.unwrap();
        if r.status.is_terminal() {
            parked = r;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        parked = r;
    }
    let queued = settle(&fx.registry, &ctx, queued_run.id).await;
    assert!(
        parked.status.is_terminal(),
        "parked run resumed to a terminal state, got {:?}",
        parked.status
    );
    assert_eq!(queued.status, RunStatus::Completed);

    // The stranded approval is failed (never re-dispatched) and the run saw
    // an interrupted tool_result — not a hung approval.
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Failed);
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 100)
        .await
        .unwrap();
    assert!(messages.iter().any(|m| {
        m.role == "tool"
            && m.content
                .get("result")
                .and_then(|r| r.get("error"))
                .and_then(|e| e.as_str())
                == Some(error_code::INTERRUPTED)
    }));
    // And the write was never re-dispatched.
    assert_eq!(fx.count("tax_codes").await, 0);
}

// Validates: a cancelled run's late terminal text is discarded — the
// append+complete CAS rejects on the live-status guard, so no message row
// or completion event lands for a cancelled run.
#[tokio::test]
async fn cancelled_run_keeps_no_late_answer() {
    let fx = setup("cpr_noans").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let (run, _) = store::create_run_and_message(
        &fx.registry,
        &ctx,
        convo.id,
        store::NewRun {
            mode: RunMode::Ask,
            provider_id: None,
            model_id: None,
            step_budget: 16,
            tool_call_budget: 8,
            token_budget: None,
            deadline: None,
            idempotency_key: None,
        },
        store::NewMessage {
            run_id: None,
            role: "user",
            content: json!({"type": "text", "text": "will be cancelled"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap();
    store::cancel_run(&fx.registry, &ctx, run.id).await.unwrap();

    let appended = store::append_assistant_and_complete(
        &fx.registry,
        &ctx,
        run.id,
        convo.id,
        store::NewMessage {
            run_id: Some(run.id),
            role: "assistant",
            content: json!({"type": "text", "text": "too late"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap();
    assert!(
        appended.is_none(),
        "cancelled run must reject the terminal append"
    );
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 50)
        .await
        .unwrap();
    assert!(messages.iter().all(|m| m.role != "assistant"));
    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 100)
        .await
        .unwrap();
    assert!(events
        .iter()
        .all(|e| e.event_type != event::RUN_COMPLETED));
}

// Validates: the rolling-summary fold commits only against the observed
// (summary, watermark) pair — a concurrent fold's stale write loses the CAS
// instead of clobbering the newer summary.
#[tokio::test]
async fn summary_fold_is_cas_guarded() {
    let fx = setup("cpr_foldcas").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let wm1 = uuid::Uuid::new_v4();
    let wm2 = uuid::Uuid::new_v4();

    // First fold wins against the empty initial state.
    let applied = store::fold_summary_cas(
        &fx.registry,
        &ctx,
        convo.id,
        None,
        None,
        "summary v1".to_string(),
        wm1,
    )
    .await
    .unwrap();
    assert!(applied);

    // A concurrent folder that read the same empty state loses.
    let applied = store::fold_summary_cas(
        &fx.registry,
        &ctx,
        convo.id,
        None,
        None,
        "stale summary".to_string(),
        wm2,
    )
    .await
    .unwrap();
    assert!(!applied, "stale expected state must lose the CAS");
    let convo = store::get_conversation(&fx.registry, &ctx, convo.id)
        .await
        .unwrap();
    assert_eq!(convo.summary.as_deref(), Some("summary v1"));
    assert_eq!(convo.summary_through_message_id, Some(wm1));

    // Re-reading and folding from the observed state wins again.
    let applied = store::fold_summary_cas(
        &fx.registry,
        &ctx,
        convo.id,
        convo.summary.clone(),
        convo.summary_through_message_id,
        "summary v2".to_string(),
        wm2,
    )
    .await
    .unwrap();
    assert!(applied);
    let convo = store::get_conversation(&fx.registry, &ctx, convo.id)
        .await
        .unwrap();
    assert_eq!(convo.summary.as_deref(), Some("summary v2"));
    assert_eq!(convo.summary_through_message_id, Some(wm2));
}
