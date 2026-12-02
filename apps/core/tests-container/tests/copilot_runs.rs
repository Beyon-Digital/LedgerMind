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
use core_lib::copilot::conversations::dispatch;
use core_lib::copilot::conversations::fanout::Fanout;
use core_lib::copilot::conversations::feedback::{Feedback, FeedbackRating};
use core_lib::copilot::conversations::runner::{
    ResolveError, RunnerEngine, StartError, StartRunRequest,
};
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::*;
use rig::completion::AssistantContent;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::json;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;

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
        self.count_where(table, "TRUE").await
    }

    async fn count_where(&self, table: &str, cond: &str) -> i64 {
        let dedicated = self
            .registry
            .dedicated_tenant_pool_connection()
            .await
            .unwrap();
        let row = dedicated
            .query_one(Statement::from_string(
                DbBackend::Postgres,
                format!(
                    "SELECT count(*)::text AS n FROM \"{}\".{table} WHERE {cond}",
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

/// Activate the canonical finance lane on this fixture (HC11): copilot
/// journal tools now route `command_gate → act_gate → journal.post`, which
/// needs the entity binding + ACTIVE profile + PRIMARY book + an OPEN
/// fiscal period + catalog memberships for the scripted users + the chart
/// accounts the payloads reference.
async fn activate(fx: &Fixture) {
    use core_lib::finance::{context, identity};

    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "INSERT INTO \"{}\".workspace_preferences \
                 (base_currency,country,fiscal_year_start_month,business_type) \
                 VALUES ('USD','US',1,'service')",
                fx.schema
            ),
        ))
        .await
        .unwrap();

    let mapped = identity::map_existing_tenant(&fx.registry, fx.tenant)
        .await
        .expect("map tenant");

    let target = core_lib::db::routing::resolve_target(&fx.registry, &fx.ctx(&[]))
        .await
        .unwrap();
    core_lib::db::with_tenant_connection(&fx.registry, target, |tx| {
        Box::pin(async move {
            let book =
                context::provision_primary_book(tx, mapped.entity_id, "GL", "General ledger")
                    .await
                    .expect("primary book");
            let year = context::create_fiscal_year(
                tx,
                &context::NewFiscalYear {
                    book_id: book.id,
                    code: "FY26".into(),
                    start_date: context::AccountingDate::parse("2026-01-01").unwrap(),
                    end_date: context::AccountingDate::parse("2027-01-01").unwrap(),
                },
            )
            .await
            .expect("fiscal year");
            context::create_fiscal_period(
                tx,
                &context::NewFiscalPeriod {
                    fiscal_year_id: year.id,
                    book_id: book.id,
                    seq: 1,
                    name: "2026-01".into(),
                    start_date: context::AccountingDate::parse("2026-01-01").unwrap(),
                    end_date: context::AccountingDate::parse("2026-02-01").unwrap(),
                },
            )
            .await
            .expect("fiscal period");
            tx.execute(Statement::from_string(
                DbBackend::Postgres,
                "INSERT INTO chart_of_accounts \
                 (account_number, account_name, account_type, current_balance, is_active) \
                 VALUES \
                 ('1000','Cash','ASSET',0,true), \
                 ('4000','Revenue','REVENUE',0,true), \
                 ('2200','Tax Payable','LIABILITY',0,true)",
            ))
            .await
            .expect("chart seed");
            Ok::<(), core_lib::errors::PersistenceError>(())
        })
    })
    .await
    .unwrap();

    // The two scripted principals need catalog users + ACTIVE entity
    // memberships — resolve_mcp keys on TenantContext.user_id.
    let scopes = core_lib::workspaces::OWNER_SCOPES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    for user in [
        "11111111-1111-1111-1111-111111111111",
        "22222222-2222-2222-2222-222222222222",
    ] {
        fx.registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users \
                 (id,email,password_hash,first_name,last_name) \
                 VALUES ('{user}','{user}@cpr.test','!external-auth','','')"
            ))
            .await
            .unwrap();
        fx.registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.entity_memberships \
                 (entity_id,user_id,role,granted_scopes) \
                 VALUES ('{}','{user}','COMPANY_OWNER',ARRAY[{scopes}]::text[])",
                mapped.entity_id
            ))
            .await
            .unwrap();
    }

    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "UPDATE \"{}\".legal_entity_profile SET migration_state = 'ACTIVE'",
                fx.schema
            ),
        ))
        .await
        .unwrap();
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
        profile: None,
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
    accounting::insert_chart_account_scoped(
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

    let (cancelled, cancel_event) =
        match store::cancel_run(&fx.registry, &ctx, run.id).await.unwrap() {
            store::CancelOutcome::Cancelled(run, event) => (run, event),
            other => panic!("expected Cancelled, got {other:?}"),
        };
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
    assert!(matches!(again, store::CancelOutcome::NotFound));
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

// Validates: context_refs / attachment_ids are typed + bounded — malformed
// shapes fail at deserialization (typed ContextRef/Uuid), oversized lists
// get a 400-class Invalid, and valid refs persist verbatim. Refs of a
// resolvable kind (invoice, bill, party, item, bank_line, gst_return,
// ai_action) are checked before any run exists: at most 3, and each must name a
// record the caller may read; refs of any other kind stay audit-only.
#[tokio::test]
async fn oversized_ref_lists_are_rejected() {
    let fx = setup("cpr_refs").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let (engine, _m) = scripted_engine(&fx.registry, vec![]).await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    // Shape is enforced at deserialization (typed ContextRef / Uuid);
    // the item bound stays a runtime check.
    let mut bad = request("hi");
    bad.context_refs = Some(
        (0..33)
            .map(|i| core_lib::copilot::conversations::types::ContextRef {
                kind: "account".to_string(),
                id: format!("a-{i}"),
                label: None,
            })
            .collect(),
    );
    let outcome = engine.start_run(&ctx, convo.id, bad).await;
    assert!(matches!(
        outcome,
        Err(core_lib::copilot::conversations::runner::StartError::Invalid(_))
    ));
    let mut bad = request("hi");
    bad.attachment_ids = Some((0..33).map(|_| uuid::Uuid::new_v4()).collect());
    let outcome = engine.start_run(&ctx, convo.id, bad).await;
    assert!(matches!(
        outcome,
        Err(core_lib::copilot::conversations::runner::StartError::Invalid(_))
    ));
    // Valid refs land on the stored message verbatim.
    let mut ok = request("hi");
    let id = uuid::Uuid::new_v4();
    ok.context_refs = Some(vec![core_lib::copilot::conversations::types::ContextRef {
        kind: "media".to_string(),
        id: id.to_string(),
        label: None,
    }]);
    // A `media` ref is not a resolvable kind, so it stays audit-only and an
    // unknown id is stored as given.
    let outcome = engine.start_run(&ctx, convo.id, ok).await;
    assert!(outcome.is_ok());
    // A ref of a resolvable kind must name a record: an unknown invoice id is
    // refused before any run exists.
    let runs_before = fx.count("ai_runs").await;
    let mut unknown = request("hi");
    unknown.context_refs = Some(vec![core_lib::copilot::conversations::types::ContextRef {
        kind: "invoice".to_string(),
        id: uuid::Uuid::new_v4().to_string(),
        label: None,
    }]);
    let outcome = engine.start_run(&ctx, convo.id, unknown).await;
    assert!(
        matches!(
            &outcome,
            Err(core_lib::copilot::conversations::runner::StartError::Invalid(why))
                if why == "context not found"
        ),
        "{outcome:?}"
    );
    // So is a fourth resolvable ref, whatever the first three are.
    let mut too_many = request("hi");
    too_many.context_refs = Some(
        (0..4)
            .map(|_| core_lib::copilot::conversations::types::ContextRef {
                kind: "party".to_string(),
                id: uuid::Uuid::new_v4().to_string(),
                label: None,
            })
            .collect(),
    );
    let outcome = engine.start_run(&ctx, convo.id, too_many).await;
    assert!(
        matches!(
            &outcome,
            Err(core_lib::copilot::conversations::runner::StartError::Invalid(why))
                if why.starts_with("context accepts at most 3")
        ),
        "{outcome:?}"
    );
    assert_eq!(
        fx.count("ai_runs").await,
        runs_before,
        "a refused start leaves no run"
    );
    // An attachment must be real media the caller can read: an unknown id is
    // refused before any run exists (attachments are read into the prompt now).
    let mut with_attachment = request("hi again");
    with_attachment.attachment_ids = Some(vec![id]);
    let outcome = engine.start_run(&ctx, convo.id, with_attachment).await;
    assert!(matches!(
        outcome,
        Err(core_lib::copilot::conversations::runner::StartError::Invalid(_))
    ));
}

// Validates: a different owner's resolve attempt can never transition an
// expired proposal — their CAS is owner-scoped and loses. Expiry itself is
// a property of the row + clock, not the owner: the schema-wide sweep
// marks the row expired regardless of whose request triggers it.
#[tokio::test]
async fn expired_proposal_never_resolves_for_other_owner() {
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

    // A different owner's resolve errors and can never RESOLVE the row —
    // the sweep's expiry marking is time-driven, not owner action.
    let outcome = engine.resolve_proposal(&other, proposal.id, true).await;
    assert!(outcome.is_err());
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_ne!(
        proposal.status,
        ProposalStatus::Executed,
        "cross-owner resolve can never execute the write"
    );

    // The actual owner's late resolve resolves Stale — the row is expired.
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
            profile: None,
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

    // The stranded approval is marked stale (provably never dispatched —
    // a receipt row only exists inside the claim tx) and the run saw an
    // interrupted tool_result — not a hung approval.
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Stale);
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
            profile: None,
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
    assert!(events.iter().all(|e| e.event_type != event::RUN_COMPLETED));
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

// ===========================================================================
// Wave-3 P0 safety matrix — execution claims, receipts, cancel contract.
// Barriers here are deterministic: every ordering resolves through SQL CAS /
// the run-scoped advisory lock, and the one timing race (cancel landing
// while a provider call is in flight) uses a stub OpenAI endpoint whose
// response the test holds open until the cancel has committed.
// ===========================================================================

/// Park a `create_tax_code` write on a fresh act-mode run; returns the
/// pending proposal.
async fn parked_write(
    fx: &Fixture,
    ctx: &TenantContext,
    engine: &RunnerEngine,
) -> (Run, WriteProposal) {
    let convo = store::create_conversation(&fx.registry, ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(ctx, convo.id, act_request("add GST"))
        .await
        .unwrap();
    let run = settle(&fx.registry, ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval);
    let proposal = store::pending_proposal_for_run(&fx.registry, ctx, run.id)
        .await
        .unwrap()
        .unwrap();
    (run, proposal)
}

// Validates: F/G — once the claim CAS lands, cancel can never claim it
// prevented the side effect; it records `cancellation_requested` (409
// `write_in_progress` at the API) and the SETTLE honors the request — the
// run ends cancelled, the proposal reports what the write actually did.
#[tokio::test]
async fn claim_then_cancel_is_write_in_progress_and_settles_cancelled() {
    let fx = setup("cpr_claimcan").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "G9", "name": "GST", "jurisdiction": "IN", "inclusive": false,
                "components": [{"name": "GST", "rate": "9", "account_number": "2200"}]
            }),
        )],
    )
    .await;
    let (run, proposal) = parked_write(&fx, &ctx, &engine).await;

    store::resolve_proposal(&fx.registry, &ctx, proposal.id, true)
        .await
        .unwrap()
        .expect("approve CAS wins");
    let (proposal, execution) = store::claim_execution(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap()
        .expect("claim wins while awaiting_approval");
    assert_eq!(proposal.status, ProposalStatus::Executing);
    assert_eq!(proposal.execution_id, Some(execution.id));
    assert_eq!(execution.state, "dispatched");
    let run = store::get_run(&fx.registry, &ctx, run.id).await.unwrap();
    assert_eq!(run.status, RunStatus::Executing);

    // Cancel post-claim: NEVER a plain cancelled — the in-flight write
    // owns the outcome.
    let outcome = store::cancel_run(&fx.registry, &ctx, run.id).await.unwrap();
    let (flagged, event) = match outcome {
        store::CancelOutcome::WriteInProgress(run, event) => (run, event),
        other => panic!("expected WriteInProgress, got {other:?}"),
    };
    assert_eq!(event.event_type, event::CANCELLATION_REQUESTED);
    assert!(flagged.cancellation_requested_at.is_some());

    // The write lands; the settle honors the recorded request in the SAME
    // commit — run ends cancelled with exactly one terminal event.
    let settle = store::record_execution(
        &fx.registry,
        &ctx,
        execution.id,
        "committed",
        Some(json!({"ok": true})),
        Some(uuid::Uuid::new_v4()),
        None,
        "completed",
    )
    .await
    .unwrap()
    .expect("settle applies");
    assert_eq!(settle.run.status, RunStatus::Cancelled);
    assert_eq!(settle.proposal.status, ProposalStatus::Executed);
    let terminal = settle.terminal_event.expect("cancel honored on settle");
    assert_eq!(terminal.event_type, event::RUN_CANCELLED);
    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.event_type == event::RUN_CANCELLED)
            .count(),
        1,
        "exactly one terminal event"
    );
    // Terminal now — a second cancel reports not-found, never a double.
    assert!(matches!(
        store::cancel_run(&fx.registry, &ctx, run.id).await.unwrap(),
        store::CancelOutcome::NotFound
    ));
}

// Validates: F — the opposite ordering: cancel commits first, the claim
// CAS then loses and resolve reports Stale. The serialized order is
// deterministic (same-key advisory lock + awaiting_approval CAS).
#[tokio::test]
async fn cancel_before_claim_wins() {
    let fx = setup("cpr_canfirst").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "G7", "name": "GST", "jurisdiction": "IN", "inclusive": false,
                "components": [{"name": "GST", "rate": "7", "account_number": "2200"}]
            }),
        )],
    )
    .await;
    let (run, proposal) = parked_write(&fx, &ctx, &engine).await;

    let outcome = store::cancel_run(&fx.registry, &ctx, run.id).await.unwrap();
    assert!(matches!(outcome, store::CancelOutcome::Cancelled(..)));
    // No dispatched receipt exists → the claim CAS rejects.
    assert!(store::claim_execution(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        engine.resolve_proposal(&ctx, proposal.id, true).await,
        Err(ResolveError::Stale)
    ));
}

// Validates: I — a cancelled queued run is never executed, and no
// run.failed/run.completed can land on top of the committed cancel.
#[tokio::test]
async fn cancelled_queued_run_never_executes() {
    let fx = setup("cpr_qcancel").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let (engine, _m) = scripted_engine(&fx.registry, vec![AssistantContent::text("late")]).await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let (run, _) = store::create_run_and_message(
        &fx.registry,
        &ctx,
        convo.id,
        store::NewRun {
            profile: None,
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
            content: json!({"type": "text", "text": "queued"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap();
    assert!(matches!(
        store::cancel_run(&fx.registry, &ctx, run.id).await.unwrap(),
        store::CancelOutcome::Cancelled(..)
    ));
    // A stale execute handle wakes later — the queued→running CAS loses.
    engine.execute(&ctx, run.id).await;
    let run = store::get_run(&fx.registry, &ctx, run.id).await.unwrap();
    assert_eq!(run.status, RunStatus::Cancelled);
    assert_eq!(run.steps_used, 0);
    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 100)
        .await
        .unwrap();
    assert!(events
        .iter()
        .all(|e| e.event_type != event::RUN_FAILED && e.event_type != event::RUN_COMPLETED));
}

/// Minimal blocking OpenAI-compatible endpoint: accepts one request, holds
/// the response until `release` fires — the barrier for cancel-during-
/// inference proofs. The runner streams, so the answer is a Chat Completions
/// event stream (`sse_body`, already framed).
fn blocking_lm(
    registry: &Arc<core_lib::db::DbRegistry>,
    sse_body: String,
) -> tokio::task::JoinHandle<(RunnerEngine, Arc<Notify>, Arc<Notify>)> {
    let registry = Arc::clone(registry);
    tokio::spawn(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        {
            let (seen, release) = (seen.clone(), release.clone());
            tokio::spawn(async move {
                while let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = vec![0u8; 65536];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let clen = head
                        .split("content-length:")
                        .nth(1)
                        .and_then(|t| t.split("\r\n").next())
                        .and_then(|t| t.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    let start = head.find("\r\n\r\n").map(|i| i + 4).unwrap_or(n);
                    let mut body = n.saturating_sub(start);
                    while body < clen {
                        let m = sock.read(&mut buf).await.unwrap_or(0);
                        if m == 0 {
                            break;
                        }
                        body += m;
                    }
                    seen.notify_one();
                    release.notified().await;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        sse_body.len(),
                        sse_body
                    );
                    let _ = sock.write_all(response.as_bytes()).await;
                }
            });
        }
        let lm = dsir::LM::builder()
            .base_url(format!("http://127.0.0.1:{port}"))
            .api_key("unused".to_string())
            .build()
            .await
            .unwrap();
        (
            RunnerEngine::new(registry, None, Fanout::default()).with_lm(lm),
            seen,
            release,
        )
    })
}

// Validates: H — a cancel committed WHILE the provider call is in flight
// aborts the run before any tool processing: no tool_call row, no
// proposal, no approval event — the post-inference re-check is the gate.
#[tokio::test]
async fn cancel_during_inference_stages_no_write() {
    let fx = setup("cpr_inflight").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let arguments = serde_json::json!({
        "code": "G11", "name": "GST", "jurisdiction": "IN", "inclusive": false,
        "components": [{"name": "GST", "rate": "18", "account_number": "2200"}]
    })
    .to_string();
    let frame = |value: serde_json::Value| format!("data: {value}\n\n");
    let chunk = |delta: serde_json::Value, finish: serde_json::Value| {
        serde_json::json!({
            "id": "c1", "object": "chat.completion.chunk", "created": 1, "model": "stub",
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]
        })
    };
    let body = [
        frame(chunk(
            serde_json::json!({"tool_calls": [{
                "index": 0, "id": "call-1", "type": "function",
                "function": {"name": "create_tax_code", "arguments": arguments}
            }]}),
            serde_json::json!(null),
        )),
        frame(chunk(
            serde_json::json!({}),
            serde_json::json!("tool_calls"),
        )),
        frame(serde_json::json!({
            "id": "c1", "object": "chat.completion.chunk", "created": 1, "model": "stub",
            "choices": [],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        })),
        "data: [DONE]\n\n".to_string(),
    ]
    .concat();
    let (engine, seen, release) = blocking_lm(&fx.registry, body).await.unwrap();

    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, act_request("add GST"))
        .await
        .unwrap();
    // Barrier: the provider request is IN FLIGHT (server saw it), then the
    // cancel commits before the response is released.
    seen.notified().await;
    let outcome = store::cancel_run(&fx.registry, &ctx, run.id).await.unwrap();
    assert!(matches!(outcome, store::CancelOutcome::Cancelled(..)));
    release.notify_one();

    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Cancelled);
    assert_eq!(fx.count("ai_write_proposals").await, 0);
    assert_eq!(fx.count("ai_tool_calls").await, 0);
    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 100)
        .await
        .unwrap();
    assert!(events
        .iter()
        .all(|e| e.event_type != event::APPROVAL_REQUIRED
            && e.event_type != event::RUN_COMPLETED
            && e.event_type != event::RUN_FAILED));
}

// Validates: J/K — the park transaction is atomic: a failure ANYWHERE in
// it (here an over-long message role hits VARCHAR(15)) leaves the run
// exactly as it was — running, same sequence, no partial transcript.
#[tokio::test]
async fn park_failure_rolls_back_atomically() {
    let fx = setup("cpr_parkatomic").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write"]);
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let (run, _) = store::create_run_and_message(
        &fx.registry,
        &ctx,
        convo.id,
        store::NewRun {
            profile: None,
            mode: RunMode::Act,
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
            content: json!({"type": "text", "text": "go"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap();
    let run = store::transition_run(
        &fx.registry,
        &ctx,
        run.id,
        &[RunStatus::Queued],
        RunStatus::Running,
        None,
    )
    .await
    .unwrap()
    .unwrap();
    let tool_call = store::create_tool_call(
        &fx.registry,
        &ctx,
        run.id,
        "create_tax_code",
        Some("call-1".to_string()),
        json!({"code": "G1"}),
    )
    .await
    .unwrap();

    // One bad row inside the park tx — role exceeds VARCHAR(15).
    let stage = store::StageProposal {
        tool_call_id: tool_call.id,
        tool: "create_tax_code".to_string(),
        payload: json!({"code": "G1"}),
        assistant_message: store::NewMessage {
            run_id: Some(run.id),
            role: "assistant-but-far-too-long",
            content: json!({"type": "tool_call"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
        target: None,
        expires_at: chrono::Utc::now() + chrono::Duration::hours(24),
        skipped: vec![],
    };
    assert!(
        store::park_run_with_proposal(&fx.registry, &ctx, run.id, convo.id, stage)
            .await
            .is_err()
    );

    // Nothing leaked: run still running at its pre-park sequence, no
    // proposal, no staged transition, no transcript rows.
    let run_after = store::get_run(&fx.registry, &ctx, run.id).await.unwrap();
    assert_eq!(run_after.status, RunStatus::Running);
    assert_eq!(run_after.last_sequence, run.last_sequence);
    assert_eq!(fx.count("ai_write_proposals").await, 0);
    let tool_call = store::get_tool_call(&fx.registry, &ctx, tool_call.id)
        .await
        .unwrap();
    assert_eq!(tool_call.status, "running");
}

/// Seed a claimed 'gate' execution directly — the claim committed, then the
/// process died before settle. Returns the proposal + execution ids.
async fn stranded_gate_execution(
    fx: &Fixture,
    ctx: &TenantContext,
    engine: &RunnerEngine,
) -> (Run, WriteProposal, uuid::Uuid) {
    let convo = store::create_conversation(&fx.registry, ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(ctx, convo.id, act_request("post entry"))
        .await
        .unwrap();
    let run = settle(&fx.registry, ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval);
    let proposal = store::pending_proposal_for_run(&fx.registry, ctx, run.id)
        .await
        .unwrap()
        .unwrap();
    // Approve + claim through the real path, then age the rows so a fresh
    // engine's recovery owns them (crash between claim and settle).
    store::resolve_proposal(&fx.registry, ctx, proposal.id, true)
        .await
        .unwrap()
        .expect("approve CAS wins");
    let (proposal, execution) = store::claim_execution(&fx.registry, ctx, proposal.id)
        .await
        .unwrap()
        .unwrap();
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    for sql in [
        format!(
            "UPDATE \"{}\".ai_executions SET updated_at = NOW() - INTERVAL '1 hour'              WHERE id = '{}'",
            fx.schema, execution.id
        ),
        format!(
            "UPDATE \"{}\".ai_runs SET updated_at = NOW() - INTERVAL '1 hour'              WHERE id = '{}'",
            fx.schema, run.id
        ),
    ] {
        dedicated
            .execute(Statement::from_string(DbBackend::Postgres, sql))
            .await
            .unwrap();
    }
    (run, proposal, execution.id)
}

// Validates: G/U — a stranded 'dispatched' gate execution retries with the
// SAME execution id; event-store dedupe makes the replay a provable
// no-op-or-single-effect. The journal writes exactly once.
#[tokio::test]
async fn stranded_gate_effect_retries_exactly_once() {
    let fx = setup("cpr_gateretry").await;
    // HC11: the journal tool commits only on the canonical lane — activate
    // the fixture (chart '1000'/'4000' come seeded inside).
    activate(&fx).await;
    let ctx = fx.ctx(&["copilot:write", "ledger:write", "ledger:read"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "submit_journal_entry",
            json!({
                "description": "retry-proof entry", "value_date": "2026-01-15",
                "lines": [
                    {"account_number": "1000", "debit_amount": "100.00", "credit_amount": "0"},
                    {"account_number": "4000", "debit_amount": "0", "credit_amount": "100.00"}
                ]
            }),
        )],
    )
    .await;
    let (run, proposal, execution_id) = stranded_gate_execution(&fx, &ctx, &engine).await;

    // A different trigger user + fresh engine recover the stranded dispatch.
    let other = fx.other_ctx(&["copilot:write"]);
    let (engine2, _model2) =
        scripted_engine(&fx.registry, vec![AssistantContent::text("posted")]).await;
    engine2.recover_once(&other);

    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    // The journal wrote exactly once (2 canonical book lines = one pair).
    assert_eq!(fx.count("book_journal_lines").await, 2);
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Executed);
    let execution = store::get_execution(&fx.registry, &ctx, execution_id)
        .await
        .unwrap()
        .expect("execution row");
    assert_eq!(execution.state, "committed");

    // A second same-id dispatch is a dedupe, never a second write.
    let inv = core_lib::copilot::tools::invoke(
        &fx.registry,
        &ctx,
        "submit_journal_entry",
        json!({
            "description": "retry-proof entry", "value_date": "2026-01-15",
            "lines": [
                {"account_number": "1000", "debit_amount": "100.00", "credit_amount": "0"},
                {"account_number": "4000", "debit_amount": "0", "credit_amount": "100.00"}
            ]
        }),
        None,
        Some(execution_id),
    )
    .await
    .unwrap();
    assert!(inv.invoked);
    assert!(inv.deduplicated, "same execution_id must dedupe");
    assert_eq!(fx.count("book_journal_lines").await, 2);
}

// Validates: P0 truth — a domain REJECTION after a fully successful
// dispatch (invoked=true, GateOutcome.success=false) must NOT settle as
// committed: receipt `failed`, proposal `failed`, tool call `failed`, no
// proposal.executed, ledger untouched, and the resumed model receives the
// real rejection (status.success=false inside the tool result). HC11: the
// fixture is non-activated, so act_gate refuses `tenant_not_activated`
// after dispatch — the same settle contract a post-dispatch domain
// rejection produces.
#[tokio::test]
async fn gate_domain_rejection_never_settles_committed() {
    let fx = setup("cpr_domfail").await;
    let ctx = fx.ctx(&["copilot:write", "ledger:write", "ledger:read"]);
    // Well-formed journal payload — the canonical gate fails it at the
    // lane probe (tenant not activated): a real post-dispatch domain
    // failure, not a malformed call.
    let (engine, model) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "submit_journal_entry",
            json!({
                "description": "rejected entry", "value_date": "2026-01-15",
                "lines": [
                    {"account_number": "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789",
                     "debit_amount": "100.00", "credit_amount": "0"},
                    {"account_number": "4000",
                     "debit_amount": "0", "credit_amount": "100.00"}
                ]
            }),
        )],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, act_request("post entry"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval);
    let proposal = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
        .await
        .unwrap()
        .unwrap();
    model.push_response(AssistantContent::text("understood — it was rejected"));

    engine
        .resolve_proposal(&ctx, proposal.id, true)
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);

    let execution = store::get_execution(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap()
        .expect("execution receipt");
    assert_eq!(execution.state, "failed", "domain rejection ≠ committed");
    assert_eq!(
        execution
            .error
            .as_ref()
            .and_then(|e| e.get("code"))
            .and_then(|c| c.as_str()),
        Some("domain_rejected")
    );
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Failed);
    let tool_call = store::get_tool_call(&fx.registry, &ctx, proposal.tool_call_id)
        .await
        .unwrap();
    assert_eq!(tool_call.status, "failed");
    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 200)
        .await
        .unwrap();
    assert!(
        events
            .iter()
            .all(|e| e.event_type != event::PROPOSAL_EXECUTED),
        "proposal.executed emitted for a rejected effect"
    );
    assert_eq!(fx.count("projected_ledger_entries").await, 0);
    assert_eq!(fx.count("events").await, 0);
    // The tool_result the model resumed on carries the real rejection.
    assert_eq!(
        fx.count_where(
            "ai_messages",
            "role = 'tool' AND content #>> '{result,status,success}' = 'false'"
        )
        .await,
        1,
        "resumed model did not receive the domain failure"
    );
}

// Validates: P0 truth on the recovery path — a stranded 'gate' dispatch
// retried after restart that lands a domain rejection settles `failed`
// (never committed, never proposal.executed, ledger untouched). The
// recovered run resumes and the model sees the real rejection.
#[tokio::test]
async fn recovered_gate_rejection_never_settles_committed() {
    let fx = setup("cpr_recdomf").await;
    let ctx = fx.ctx(&["copilot:write", "ledger:write", "ledger:read"]);
    let (engine, model) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "submit_journal_entry",
            json!({
                "description": "rejected entry", "value_date": "2026-01-15",
                "lines": [
                    {"account_number": "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789",
                     "debit_amount": "100.00", "credit_amount": "0"},
                    {"account_number": "4000",
                     "debit_amount": "0", "credit_amount": "100.00"}
                ]
            }),
        )],
    )
    .await;
    let (run, proposal, execution_id) = stranded_gate_execution(&fx, &ctx, &engine).await;
    let _ = model; // engine1's script is consumed; recovery drives engine2.

    let other = fx.other_ctx(&["copilot:write"]);
    let (engine2, _model2) =
        scripted_engine(&fx.registry, vec![AssistantContent::text("noted")]).await;
    engine2.recover_once(&other);

    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    let execution = store::get_execution(&fx.registry, &ctx, execution_id)
        .await
        .unwrap()
        .expect("execution receipt");
    assert_eq!(execution.state, "failed");
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Failed);
    assert_eq!(fx.count("projected_ledger_entries").await, 0);
    assert_eq!(fx.count("events").await, 0);
    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 200)
        .await
        .unwrap();
    assert!(events
        .iter()
        .all(|e| e.event_type != event::PROPOSAL_EXECUTED));
}

// Validates: G5/U — a stranded 'internal' (non-gate) dispatched execution
// can neither prove nor disprove its commit → ambiguous +
// execution_unknown + run.failed, NEVER a blind retry.
#[tokio::test]
async fn stranded_internal_effect_recovers_ambiguous() {
    let fx = setup("cpr_amb").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "G21", "name": "GST", "jurisdiction": "IN", "inclusive": false,
                "components": [{"name": "GST", "rate": "21", "account_number": "2200"}]
            }),
        )],
    )
    .await;
    let (run, proposal, execution_id) = stranded_gate_execution(&fx, &ctx, &engine).await;
    // Reclassify: pretend the tool was an internal (non-deduped) effect.
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "UPDATE \"{}\".ai_executions SET effect_kind = 'internal' WHERE id = '{}'",
                fx.schema, execution_id
            ),
        ))
        .await
        .unwrap();

    let other = fx.other_ctx(&["copilot:write"]);
    let (engine2, _m2) = scripted_engine(&fx.registry, vec![]).await;
    engine2.recover_once(&other);

    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Failed);
    let execution = store::get_execution(&fx.registry, &ctx, execution_id)
        .await
        .unwrap()
        .expect("execution row");
    assert_eq!(execution.state, "ambiguous");
    assert_eq!(execution.recovery_disposition.as_deref(), Some("ambiguous"));
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::ExecutionUnknown);
    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 100)
        .await
        .unwrap();
    assert!(events.iter().any(|e| {
        e.event_type == event::RUN_FAILED
            && e.data.get("code").and_then(|c| c.as_str()) == Some(error_code::EXECUTION_UNKNOWN)
    }));
    // Never retried — the write is absent.
    assert_eq!(fx.count("tax_codes").await, 0);
}

// Validates: U — a receipt whose STATE committed but whose settle was lost
// replays the recorded outcome (no re-dispatch): proposal settles, the run
// resumes, and the result message carries the stored receipt payload.
#[tokio::test]
async fn committed_receipt_replays_lost_settle() {
    let fx = setup("cpr_replay").await;
    let ctx = fx.ctx(&["copilot:write", "ledger:write", "ledger:read"]);
    for spec in [
        AccountSpec {
            account_number: "1000".to_string(),
            account_name: "Cash".to_string(),
            account_type: "ASSET".to_string(),
            is_active: None,
        },
        AccountSpec {
            account_number: "4000".to_string(),
            account_name: "Revenue".to_string(),
            account_type: "REVENUE".to_string(),
            is_active: None,
        },
    ] {
        accounting::insert_chart_account_scoped(&fx.registry, &ctx, &spec)
            .await
            .unwrap();
    }
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "submit_journal_entry",
            json!({
                "description": "replay entry", "value_date": "2026-01-16",
                "lines": [
                    {"account_number": "1000", "debit_amount": "50.00", "credit_amount": "0"},
                    {"account_number": "4000", "debit_amount": "0", "credit_amount": "50.00"}
                ]
            }),
        )],
    )
    .await;
    let (run, proposal, execution_id) = stranded_gate_execution(&fx, &ctx, &engine).await;
    // The write committed; only the settle row updates were lost — mark the
    // receipt committed with its stored result, proposal still executing.
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "UPDATE \"{}\".ai_executions SET state = 'committed',                  result = '{{\"ok\":true}}'::jsonb, completed_at = NOW() - INTERVAL '1 hour'                  WHERE id = '{}'",
                fx.schema, execution_id
            ),
        ))
        .await
        .unwrap();

    let other = fx.other_ctx(&["copilot:write"]);
    let (engine2, _m2) = scripted_engine(&fx.registry, vec![AssistantContent::text("done")]).await;
    engine2.recover_once(&other);

    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    let proposal = store::get_proposal(&fx.registry, &ctx, proposal.id)
        .await
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Executed);
    // The replay settles the RECEIPT — it never re-invokes the tool.
    assert_eq!(fx.count("projected_ledger_entries").await, 0);
}

// Validates: L — an expired proposal is swept atomically: proposal →
// expired, the run leaves awaiting_approval with its events, a durable
// expiry tool_result exists for replay, and the run resumes to completion.
#[tokio::test]
async fn expired_proposal_sweep_resumes_run() {
    let fx = setup("cpr_sweep").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let (engine, model) = scripted_engine(
        &fx.registry,
        vec![AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "G5", "name": "GST", "jurisdiction": "IN", "inclusive": false,
                "components": [{"name": "GST", "rate": "5", "account_number": "2200"}]
            }),
        )],
    )
    .await;
    let (run, proposal) = parked_write(&fx, &ctx, &engine).await;
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "UPDATE \"{}\".ai_write_proposals SET expires_at = NOW() - INTERVAL '1 hour'                  WHERE id = '{}'",
                fx.schema, proposal.id
            ),
        ))
        .await
        .unwrap();

    let work = store::sweep_expired_proposals(&fx.registry, &ctx)
        .await
        .unwrap();
    assert_eq!(work.len(), 1);
    let item = &work[0];
    assert_eq!(item.proposal.status, ProposalStatus::Expired);
    let types: Vec<&str> = item.events.iter().map(|e| e.event_type.as_str()).collect();
    assert!(types.contains(&event::PROPOSAL_EXPIRED));
    assert!(types.contains(&event::RUN_RESUMED));
    let run = store::get_run(&fx.registry, &ctx, run.id).await.unwrap();
    assert_eq!(run.status, RunStatus::Running);

    // The durable expiry tool_result exists before the model resumes.
    let messages = store::list_messages(&fx.registry, &ctx, item.conversation_id, 50)
        .await
        .unwrap();
    assert!(messages.iter().any(|m| {
        m.role == "tool"
            && m.content
                .get("result")
                .and_then(|r| r.get("error"))
                .and_then(|e| e.as_str())
                == Some(error_code::PROPOSAL_EXPIRED)
    }));

    // The engine resumes the run under the model — it completes.
    model.push_response(AssistantContent::text("proposal expired, skipping."));
    engine.execute(&ctx, run.id).await;
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
}

// ===========================================================================
// Streaming: durable, sequenced `message.delta` events (requirement 3.4)
// ===========================================================================

/// `(sequence, turn, text)` of every `message.delta` event, in order.
fn deltas_of(events: &[RunEvent]) -> Vec<(i64, i64, String)> {
    events
        .iter()
        .filter(|e| e.event_type == event::MESSAGE_DELTA)
        .map(|e| {
            (
                e.sequence,
                e.data["turn"].as_i64().expect("delta carries its turn"),
                e.data["delta"]
                    .as_str()
                    .expect("delta carries text")
                    .to_string(),
            )
        })
        .collect()
}

fn sequence_of(events: &[RunEvent], event_type: &str) -> i64 {
    events
        .iter()
        .find(|e| e.event_type == event_type)
        .unwrap_or_else(|| panic!("no {event_type} event"))
        .sequence
}

fn chunks(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

fn assert_gap_free(events: &[RunEvent]) {
    for (i, e) in events.iter().enumerate() {
        assert_eq!(e.sequence, (i + 1) as i64, "gap at event {i}");
    }
}

fn assistant_text(messages: &[Message]) -> String {
    messages
        .iter()
        .rev()
        .find(|m| m.role == "assistant" && m.content.get("type") == Some(&json!("text")))
        .expect("assistant text message")
        .content["text"]
        .as_str()
        .unwrap()
        .to_string()
}

// Validates: Requirements 3.4 — a streamed answer is written as durable,
// gap-free message.delta events whose joined text equals the completed
// message, all below message.completed; and a replay by after_sequence
// returns each delta exactly once.
#[tokio::test]
async fn streamed_answer_is_durable_gap_free_and_replays_once() {
    let fx = setup("cpr_stream").await;
    let ctx = fx.ctx(&["copilot:write", "ledger:read"]);
    let (engine, model) = scripted_engine(&fx.registry, vec![]).await;
    model.push_stream(
        chunks(&["The trial ", "balance ", "balances ", "- héllo €."]),
        std::time::Duration::from_millis(20),
        rig::completion::Usage::new(),
    );
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, request("check my books"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);

    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 500)
        .await
        .unwrap();
    assert_gap_free(&events);
    let deltas = deltas_of(&events);
    assert!(
        deltas.len() >= 2,
        "first text is written at once, the rest coalesced: {deltas:?}"
    );
    assert!(deltas.iter().all(|(_, turn, _)| *turn == 1));
    let joined: String = deltas.iter().map(|(_, _, t)| t.as_str()).collect();
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 50)
        .await
        .unwrap();
    assert_eq!(joined, assistant_text(&messages));
    assert_eq!(joined, "The trial balance balances - héllo €.");
    let completed = sequence_of(&events, event::MESSAGE_COMPLETED);
    assert!(deltas.iter().all(|(seq, _, _)| *seq < completed));
    assert!(completed < sequence_of(&events, event::RUN_COMPLETED));

    // Replay in pages by after_sequence: every event once, in order.
    let mut replayed = Vec::new();
    let mut after = 0;
    loop {
        let page = store::events_after(&fx.registry, &ctx, run.id, after, 2)
            .await
            .unwrap();
        let Some(last) = page.last() else { break };
        after = last.sequence;
        replayed.extend(page);
    }
    assert_eq!(
        replayed.iter().map(|e| e.sequence).collect::<Vec<_>>(),
        events.iter().map(|e| e.sequence).collect::<Vec<_>>()
    );
    assert_eq!(deltas_of(&replayed), deltas);
}

// Validates: Requirements 3.4 — per-turn drain: every delta of a tool turn
// sorts below that turn's tool.started, and every final-turn delta below
// message.completed; turns are numbered by model turn.
#[tokio::test]
async fn tool_turn_deltas_sort_below_the_tool_and_final_deltas_below_completion() {
    let fx = setup("cpr_streamtool").await;
    let ctx = fx.ctx(&["copilot:write", "ledger:read"]);
    let (engine, model) = scripted_engine(&fx.registry, vec![]).await;
    let delay = std::time::Duration::from_millis(25);
    model.push_stream_then_tool_call(
        chunks(&["Checking ", "the ", "books."]),
        delay,
        AssistantContent::tool_call(
            "call-1",
            "trial_balance",
            json!({"start": "2026-01-01", "end": "2026-12-31"}),
        ),
        rig::completion::Usage::new(),
    );
    model.push_stream(
        chunks(&["It ", "is ", "balanced."]),
        delay,
        rig::completion::Usage::new(),
    );
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, request("trial balance?"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);

    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 500)
        .await
        .unwrap();
    assert_gap_free(&events);
    let deltas = deltas_of(&events);
    let turn1: Vec<_> = deltas.iter().filter(|(_, t, _)| *t == 1).collect();
    let turn2: Vec<_> = deltas.iter().filter(|(_, t, _)| *t == 2).collect();
    assert_eq!(
        turn1.len() + turn2.len(),
        deltas.len(),
        "only turns 1 and 2"
    );
    assert!(!turn1.is_empty() && !turn2.is_empty());

    let tool_started = sequence_of(&events, event::TOOL_STARTED);
    assert!(
        turn1.iter().all(|(seq, _, _)| *seq < tool_started),
        "turn-1 deltas sort below tool.started"
    );
    let joined1: String = turn1.iter().map(|(_, _, t)| t.as_str()).collect();
    assert_eq!(joined1, "Checking the books.");
    // Turn 2 starts only after the tool ran.
    assert!(turn2.iter().all(|(seq, _, _)| *seq > tool_started));
    let completed = sequence_of(&events, event::MESSAGE_COMPLETED);
    assert!(turn2.iter().all(|(seq, _, _)| *seq < completed));
    let joined2: String = turn2.iter().map(|(_, _, t)| t.as_str()).collect();
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 50)
        .await
        .unwrap();
    assert_eq!(joined2, assistant_text(&messages));
    // The tool turn's narration is not part of any persisted answer.
    assert!(!messages
        .iter()
        .any(|m| m.content.to_string().contains("Checking the books.")));
}

// Validates: Requirements 3.4 — a run that parks for approval after a
// streamed turn keeps that turn's deltas, all below the proposal event; and
// append_run_event_if_running writes nothing (None) for a run that is not
// running: awaiting approval, queued, completed, cancelled; foreign owner.
#[tokio::test]
async fn parked_run_keeps_its_deltas_and_conditional_append_needs_running() {
    let fx = setup("cpr_streampark").await;
    let ctx = fx.ctx(&["copilot:write", "tax:write", "tax:read"]);
    let (engine, model) = scripted_engine(&fx.registry, vec![]).await;
    model.push_stream_then_tool_call(
        chunks(&["I will ", "add GST."]),
        std::time::Duration::from_millis(25),
        AssistantContent::tool_call(
            "call-1",
            "create_tax_code",
            json!({
                "code": "GST18", "name": "GST 18%", "jurisdiction": "IN",
                "inclusive": false,
                "components": [{"name": "GST", "rate": "18", "account_number": "2200"}]
            }),
        ),
        rig::completion::Usage::new(),
    );
    let (run, _proposal) = parked_write(&fx, &ctx, &engine).await;
    assert_eq!(run.status, RunStatus::AwaitingApproval);
    let events = store::events_after(&fx.registry, &ctx, run.id, 0, 500)
        .await
        .unwrap();
    assert_gap_free(&events);
    let deltas = deltas_of(&events);
    assert!(!deltas.is_empty());
    let joined: String = deltas.iter().map(|(_, _, t)| t.as_str()).collect();
    assert_eq!(joined, "I will add GST.");
    let approval = sequence_of(&events, event::APPROVAL_REQUIRED);
    assert!(deltas.iter().all(|(seq, _, _)| *seq < approval));
    let last = events.last().unwrap().sequence;

    // Awaiting approval: refused, and nothing was appended.
    let none = store::append_run_event_if_running(
        &fx.registry,
        &ctx,
        run.id,
        event::MESSAGE_DELTA,
        json!({"delta": "late", "turn": 9}),
    )
    .await
    .unwrap();
    assert!(none.is_none());
    let after = store::events_after(&fx.registry, &ctx, run.id, 0, 500)
        .await
        .unwrap();
    assert_eq!(after.last().unwrap().sequence, last);

    // Cancelled: refused.
    store::cancel_run(&fx.registry, &ctx, run.id).await.unwrap();
    assert!(store::append_run_event_if_running(
        &fx.registry,
        &ctx,
        run.id,
        event::MESSAGE_DELTA,
        json!({"delta": "late", "turn": 9}),
    )
    .await
    .unwrap()
    .is_none());

    // Queued, then running, then completed.
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let (fresh, _) = store::create_run_and_message(
        &fx.registry,
        &ctx,
        convo.id,
        store::NewRun {
            profile: None,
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
            content: json!({"type": "text", "text": "hello"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap();
    let delta = |text: &str| json!({"delta": text, "turn": 1});
    assert!(store::append_run_event_if_running(
        &fx.registry,
        &ctx,
        fresh.id,
        event::MESSAGE_DELTA,
        delta("queued"),
    )
    .await
    .unwrap()
    .is_none());
    store::transition_run(
        &fx.registry,
        &ctx,
        fresh.id,
        &[RunStatus::Queued],
        RunStatus::Running,
        None,
    )
    .await
    .unwrap()
    .expect("queued to running");
    let first = store::append_run_event_if_running(
        &fx.registry,
        &ctx,
        fresh.id,
        event::MESSAGE_DELTA,
        delta("one"),
    )
    .await
    .unwrap()
    .expect("a running run accepts a delta");
    let second = store::append_run_event_if_running(
        &fx.registry,
        &ctx,
        fresh.id,
        event::MESSAGE_DELTA,
        delta("two"),
    )
    .await
    .unwrap()
    .expect("and the next");
    assert_eq!((first.sequence, second.sequence), (1, 2));
    // Another person's run is not theirs to write to.
    assert!(store::append_run_event_if_running(
        &fx.registry,
        &fx.other_ctx(&["copilot:write"]),
        fresh.id,
        event::MESSAGE_DELTA,
        delta("foreign"),
    )
    .await
    .unwrap()
    .is_none());
    store::append_assistant_and_complete(
        &fx.registry,
        &ctx,
        fresh.id,
        convo.id,
        store::NewMessage {
            run_id: Some(fresh.id),
            role: "assistant",
            content: json!({"type": "text", "text": "onetwo"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap()
    .expect("completes");
    assert!(store::append_run_event_if_running(
        &fx.registry,
        &ctx,
        fresh.id,
        event::MESSAGE_DELTA,
        delta("after completion"),
    )
    .await
    .unwrap()
    .is_none());
}

/// A fresh conversation holding one queued run (optionally with a deadline)
/// and its user message, plus the engine that will execute it.
async fn queued_stream_run(
    fx: &Fixture,
    ctx: &TenantContext,
    deadline: Option<chrono::DateTime<chrono::Utc>>,
) -> (uuid::Uuid, uuid::Uuid) {
    let convo = store::create_conversation(&fx.registry, ctx, None)
        .await
        .unwrap();
    let (run, _) = store::create_run_and_message(
        &fx.registry,
        ctx,
        convo.id,
        store::NewRun {
            profile: None,
            mode: RunMode::Ask,
            provider_id: None,
            model_id: None,
            step_budget: 16,
            tool_call_budget: 8,
            token_budget: None,
            deadline,
            idempotency_key: None,
        },
        store::NewMessage {
            run_id: None,
            role: "user",
            content: json!({"type": "text", "text": "stream then stop"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap();
    (convo.id, run.id)
}

/// Poll until the run has written at least one delta; panics when none ever
/// appears, so a test cannot pass without text having flowed.
async fn wait_for_first_delta(fx: &Fixture, ctx: &TenantContext, run_id: uuid::Uuid) {
    for _ in 0..400 {
        let events = store::events_after(&fx.registry, ctx, run_id, 0, 500)
            .await
            .unwrap();
        if !deltas_of(&events).is_empty() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("run {run_id} never wrote a message.delta");
}

/// The run's events once it is terminal: gap-free, ending in `terminal`, with
/// at least one delta, every delta below that last event, and no assistant
/// message persisted. Returns the deltas' joined text.
async fn assert_deltas_end_below_terminal(
    fx: &Fixture,
    ctx: &TenantContext,
    run_id: uuid::Uuid,
    conversation_id: uuid::Uuid,
    terminal: &str,
) -> String {
    let events = store::events_after(&fx.registry, ctx, run_id, 0, 500)
        .await
        .unwrap();
    assert_gap_free(&events);
    let last = events.last().unwrap();
    assert_eq!(last.event_type, terminal);
    let deltas = deltas_of(&events);
    assert!(!deltas.is_empty(), "no delta was ever written");
    assert!(
        deltas.iter().all(|(seq, _, _)| *seq < last.sequence),
        "a delta sorts above {terminal}: {deltas:?}"
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| event::is_terminal(&e.event_type))
            .count(),
        1,
        "exactly one terminal event"
    );
    let messages = store::list_messages(&fx.registry, ctx, conversation_id, 50)
        .await
        .unwrap();
    assert!(messages.iter().all(|m| m.role != "assistant"));
    deltas.iter().map(|(_, _, t)| t.as_str()).collect()
}

fn spawn_execute(
    engine: RunnerEngine,
    ctx: &TenantContext,
    run_id: uuid::Uuid,
) -> tokio::task::JoinHandle<()> {
    let ctx = ctx.clone();
    tokio::spawn(async move { engine.execute(&ctx, run_id).await })
}

async fn runner_exits(runner: tokio::task::JoinHandle<()>) {
    tokio::time::timeout(std::time::Duration::from_secs(10), runner)
        .await
        .expect("runner exits")
        .unwrap();
}

const SLOW_CHUNKS: [&str; 8] = ["a ", "b ", "c ", "d ", "e ", "f ", "g ", "h "];

// Validates: Requirements 3.4 — cancelling between scripted chunks leaves no
// delta above run.cancelled, the runner exits, and no answer is persisted.
// Text provably flowed before the cancel, and the chunks after it were not
// written (the running guard discarded them).
#[tokio::test]
async fn cancel_between_chunks_leaves_no_delta_above_run_cancelled() {
    let fx = setup("cpr_streamcancel").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let (engine, model) = scripted_engine(&fx.registry, vec![]).await;
    model.push_stream(
        chunks(&SLOW_CHUNKS),
        std::time::Duration::from_millis(150),
        rig::completion::Usage::new(),
    );
    let (convo_id, run_id) = queued_stream_run(&fx, &ctx, None).await;
    let runner = spawn_execute(engine, &ctx, run_id);

    wait_for_first_delta(&fx, &ctx, run_id).await;
    let before = deltas_of(
        &store::events_after(&fx.registry, &ctx, run_id, 0, 500)
            .await
            .unwrap(),
    );
    assert!(!before.is_empty(), "text flowed before the cancel");
    let cancelled = match store::cancel_run(&fx.registry, &ctx, run_id).await.unwrap() {
        store::CancelOutcome::Cancelled(_, event) => event,
        other => panic!("expected Cancelled, got {other:?}"),
    };
    // The runner exits (the scripted stream runs out, and the deltas it
    // could not write were discarded rather than blocking it).
    runner_exits(runner).await;

    let joined =
        assert_deltas_end_below_terminal(&fx, &ctx, run_id, convo_id, event::RUN_CANCELLED).await;
    let events = store::events_after(&fx.registry, &ctx, run_id, 0, 500)
        .await
        .unwrap();
    assert_eq!(events.last().unwrap().sequence, cancelled.sequence);
    let all = SLOW_CHUNKS.concat();
    assert!(
        all.starts_with(&joined) && joined.len() < all.len(),
        "later chunks were discarded, not written: {joined:?}"
    );
    let run = store::get_run(&fx.registry, &ctx, run_id).await.unwrap();
    assert_eq!(run.status, RunStatus::Cancelled);
}

// Validates: Requirements 3.4 — a provider that fails after partial text:
// the deltas it produced stay, the run fails provider_unavailable, and every
// delta sorts below run.failed with no assistant message persisted.
#[tokio::test]
async fn provider_error_after_partial_deltas_fails_the_run_above_its_deltas() {
    let fx = setup("cpr_streamerr").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let (engine, model) = scripted_engine(&fx.registry, vec![]).await;
    model.push_stream_then_error(
        chunks(&["partial ", "answer "]),
        std::time::Duration::from_millis(20),
        "provider dropped the stream",
    );
    let (convo_id, run_id) = queued_stream_run(&fx, &ctx, None).await;
    runner_exits(spawn_execute(engine, &ctx, run_id)).await;

    let run = store::get_run(&fx.registry, &ctx, run_id).await.unwrap();
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(
        run.error.as_ref().and_then(|e| e["code"].as_str()),
        Some("provider_unavailable")
    );
    let joined =
        assert_deltas_end_below_terminal(&fx, &ctx, run_id, convo_id, event::RUN_FAILED).await;
    assert_eq!(joined, "partial answer ");
}

// Validates: Requirements 3.4 — the run deadline drops the call mid-stream:
// the consumer is still drained, the run fails deadline_exceeded, the runner
// exits, and every delta sorts below run.failed.
#[tokio::test]
async fn deadline_mid_stream_drains_the_consumer_and_fails_above_its_deltas() {
    let fx = setup("cpr_streamdeadline").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let (engine, model) = scripted_engine(&fx.registry, vec![]).await;
    model.push_stream(
        chunks(&SLOW_CHUNKS),
        std::time::Duration::from_millis(200),
        rig::completion::Usage::new(),
    );
    let deadline = chrono::Utc::now() + chrono::Duration::milliseconds(700);
    let (convo_id, run_id) = queued_stream_run(&fx, &ctx, Some(deadline)).await;
    runner_exits(spawn_execute(engine, &ctx, run_id)).await;

    let run = store::get_run(&fx.registry, &ctx, run_id).await.unwrap();
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(
        run.error.as_ref().and_then(|e| e["code"].as_str()),
        Some("deadline_exceeded")
    );
    let joined =
        assert_deltas_end_below_terminal(&fx, &ctx, run_id, convo_id, event::RUN_FAILED).await;
    let all = SLOW_CHUNKS.concat();
    assert!(
        all.starts_with(&joined) && joined.len() < all.len(),
        "the call was dropped mid-stream: {joined:?}"
    );
}

// Validates: Requirements 3.4 — a non-cancel terminal transition by another
// actor mid-stream (the run is failed from outside): the running guard makes
// every later delta append a no-op, the runner exits without a second
// terminal event, and every delta sorts below the external run.failed.
#[tokio::test]
async fn external_failure_mid_stream_leaves_no_delta_above_run_failed() {
    let fx = setup("cpr_streamextfail").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let (engine, model) = scripted_engine(&fx.registry, vec![]).await;
    model.push_stream(
        chunks(&SLOW_CHUNKS),
        std::time::Duration::from_millis(150),
        rig::completion::Usage::new(),
    );
    let (convo_id, run_id) = queued_stream_run(&fx, &ctx, None).await;
    let runner = spawn_execute(engine, &ctx, run_id);

    wait_for_first_delta(&fx, &ctx, run_id).await;
    let (failed_run, failed_event) =
        store::fail_run_with_event(&fx.registry, &ctx, run_id, "interrupted", "stopped by ops")
            .await
            .unwrap()
            .expect("a running run can be failed");
    assert_eq!(failed_run.status, RunStatus::Failed);
    runner_exits(runner).await;

    let joined =
        assert_deltas_end_below_terminal(&fx, &ctx, run_id, convo_id, event::RUN_FAILED).await;
    let events = store::events_after(&fx.registry, &ctx, run_id, 0, 500)
        .await
        .unwrap();
    assert_eq!(events.last().unwrap().sequence, failed_event.sequence);
    let all = SLOW_CHUNKS.concat();
    assert!(
        all.starts_with(&joined) && joined.len() < all.len(),
        "later chunks were discarded, not written: {joined:?}"
    );
    let run = store::get_run(&fx.registry, &ctx, run_id).await.unwrap();
    assert_eq!(
        run.error.as_ref().and_then(|e| e["code"].as_str()),
        Some("interrupted")
    );
}

// ---------------------------------------------------------------------------
// Phase 2c-2: trigger-origin runs (run origin, creation seam, recovery)
// ---------------------------------------------------------------------------

/// An inert automation row to authorise trigger runs (the `ai_runs.automation_id`
/// foreign key).
async fn trigger_automation(fx: &Fixture) -> uuid::Uuid {
    let id = uuid::Uuid::new_v4();
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "INSERT INTO \"{}\".agent_automations (automation_id, tenant_id, entity_id, \
                 name, profile_id, worker_principal_id, schedule_kind, action_kind, max_runs, \
                 state, created_by_kind, created_by_id) \
                 VALUES ('{id}', '{}', '{}', 'trigger-test-{id}', 'agent.ap_specialist', '{}', \
                 'NONE', 'NONE', 100, 'ACTIVE', 'USER', 'owner')",
                fx.schema,
                fx.tenant,
                uuid::Uuid::new_v4(),
                uuid::Uuid::new_v4()
            ),
        ))
        .await
        .unwrap();
    id
}

async fn new_trigger(
    fx: &Fixture,
    ctx: &TenantContext,
    kind: TriggerKind,
    key: &str,
    subject: serde_json::Value,
) -> (Run, bool) {
    store::create_trigger_run(
        &fx.registry,
        ctx,
        store::NewTriggerRun {
            automation_id: trigger_automation(fx).await,
            kind,
            entity_id: uuid::Uuid::new_v4(),
            subject,
            dedupe_key: key.to_string(),
        },
    )
    .await
    .expect("trigger run")
}

// Validates: a trigger run is created once per job key, with the kind's fixed
// mode, profile, budgets and initiating message; chat runs stay chat.
#[tokio::test]
async fn trigger_run_creation_is_idempotent_and_fixed_by_its_kind() {
    let fx = setup("cpr_trigger_create").await;
    let ctx = fx.ctx(&["ledger:read", "ledger:write"]);
    let version = uuid::Uuid::new_v4().to_string();
    let subject = json!({"evidence_version_id": version, "extraction_run_id": "x1"});

    let (run, created) = new_trigger(
        &fx,
        &ctx,
        TriggerKind::DocumentRegistered,
        "agent.run:document:v1",
        subject.clone(),
    )
    .await;
    assert!(created);
    assert_eq!(run.origin, RunOrigin::Trigger);
    assert_eq!(run.status, RunStatus::Queued);
    assert_eq!(run.mode, RunMode::Act);
    assert_eq!(run.profile.as_deref(), Some("agent.ap_specialist"));
    assert_eq!(run.trigger_kind, Some(TriggerKind::DocumentRegistered));
    assert_eq!(run.trigger_subject, Some(subject.clone()));
    assert!(run.automation_id.is_some() && run.trigger_entity_id.is_some());
    assert_eq!(run.step_budget, 8);
    assert_eq!(run.tool_call_budget, 6);
    assert_eq!(run.token_budget, Some(60_000));
    assert_eq!(
        run.idempotency_key.as_deref(),
        Some("agent.run:document:v1")
    );
    let left = (run.deadline.expect("deadline") - chrono::Utc::now()).num_seconds();
    assert!((290..=300).contains(&left), "deadline in {left}s");

    // The same key again: the same run, nothing written.
    let (again, created_again) = new_trigger(
        &fx,
        &ctx,
        TriggerKind::DocumentRegistered,
        "agent.run:document:v1",
        subject,
    )
    .await;
    assert!(!created_again);
    assert_eq!(again.id, run.id);
    assert_eq!(fx.count("ai_conversations").await, 1);
    assert_eq!(fx.count("ai_runs").await, 1);
    assert_eq!(fx.count("ai_messages").await, 1);

    // The initiating message is the kind's fixed instruction plus the pinned ref.
    let messages = store::list_messages(&fx.registry, &ctx, run.conversation_id, 10)
        .await
        .unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role, "user");
    assert_eq!(messages[0].content["type"], json!("trigger"));
    assert_eq!(messages[0].content["kind"], json!("DOCUMENT_REGISTERED"));
    assert_eq!(
        messages[0].content["text"],
        json!(dispatch::kind_instruction(TriggerKind::DocumentRegistered))
    );
    assert_eq!(
        messages[0].context_refs,
        json!([{"kind": "evidence_version", "id": version}])
    );

    // Another key is another conversation; the other kinds are read-only runs.
    let (bank, created_bank) = new_trigger(
        &fx,
        &ctx,
        TriggerKind::BankImportCommitted,
        "agent.run:bank:b1",
        json!({"import_id": "b1"}),
    )
    .await;
    assert!(created_bank);
    assert_ne!(bank.conversation_id, run.conversation_id);
    assert_eq!(bank.mode, RunMode::Analyze);
    assert_eq!(bank.profile, None);

    // Only the run-as owner can see it.
    let other = fx.other_ctx(&["ledger:read"]);
    assert!(store::get_run(&fx.registry, &other, run.id).await.is_err());

    // A chat run is still chat, with no trigger fields.
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let (chat, _) = store::create_run_and_message(
        &fx.registry,
        &ctx,
        convo.id,
        store::NewRun {
            profile: None,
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
            content: json!({"type": "text", "text": "hi"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(chat.origin, RunOrigin::Chat);
    assert!(chat.automation_id.is_none() && chat.trigger_kind.is_none());
    assert!(chat.trigger_entity_id.is_none() && chat.trigger_subject.is_none());
}

// Validates: the table refuses a half-formed origin (a trigger run without its
// automation or entity, a chat run carrying trigger fields, an unknown kind).
#[tokio::test]
async fn the_origin_check_refuses_half_formed_runs() {
    let fx = setup("cpr_trigger_check").await;
    let ctx = fx.ctx(&["ledger:read"]);
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let automation = trigger_automation(&fx).await;
    let entity = uuid::Uuid::new_v4();
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    let insert = |origin: &str,
                  automation: Option<uuid::Uuid>,
                  kind: Option<&str>,
                  entity: Option<uuid::Uuid>| {
        let quote = |v: Option<String>| v.map_or("NULL".to_string(), |v| format!("'{v}'"));
        format!(
            "INSERT INTO \"{}\".ai_runs (id, conversation_id, status, mode, \
             proposed_by_user_id, origin, automation_id, trigger_kind, trigger_entity_id) \
             VALUES ('{}', '{}', 'queued', 'ask', '{}', '{origin}', {}, {}, {})",
            fx.schema,
            uuid::Uuid::new_v4(),
            convo.id,
            uuid::Uuid::new_v4(),
            quote(automation.map(|a| a.to_string())),
            quote(kind.map(str::to_string)),
            quote(entity.map(|e| e.to_string())),
        )
    };
    // The well-formed trigger row is accepted, so every refusal below is the
    // origin check and nothing else.
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            insert(
                "trigger",
                Some(automation),
                Some("DAILY_SWEEP"),
                Some(entity),
            ),
        ))
        .await
        .expect("a well-formed trigger row");
    for (label, sql) in [
        (
            "trigger without automation",
            insert("trigger", None, Some("DAILY_SWEEP"), Some(entity)),
        ),
        (
            "trigger without entity",
            insert("trigger", Some(automation), Some("DAILY_SWEEP"), None),
        ),
        (
            "trigger with an unknown kind",
            insert("trigger", Some(automation), Some("WEEKLY"), Some(entity)),
        ),
        (
            "chat carrying a trigger kind",
            insert("chat", None, Some("DAILY_SWEEP"), None),
        ),
        (
            "chat carrying an automation",
            insert("chat", Some(automation), None, None),
        ),
    ] {
        let outcome = dedicated
            .execute(Statement::from_string(DbBackend::Postgres, sql))
            .await;
        let message = outcome.expect_err(label).to_string();
        assert!(message.contains("ck_ai_runs_origin"), "{label}: {message}");
    }
}

// Validates: Requirements 4.4: a trigger run found running or queued at boot is
// left to the worker (its job lease owns it); a chat run is still failed or
// re-executed by the sweep.
#[tokio::test]
async fn restart_recovery_leaves_trigger_runs_to_the_worker() {
    let fx = setup("cpr_trigger_recover").await;
    let ctx = fx.ctx(&["ledger:read", "ledger:write"]);
    let (trigger_queued, _) = new_trigger(
        &fx,
        &ctx,
        TriggerKind::DailySweep,
        "agent.run:daily:queued",
        json!({"date": "2026-11-19"}),
    )
    .await;
    let (trigger_running, _) = new_trigger(
        &fx,
        &ctx,
        TriggerKind::DailySweep,
        "agent.run:daily:running",
        json!({"date": "2026-11-20"}),
    )
    .await;
    store::transition_run(
        &fx.registry,
        &ctx,
        trigger_running.id,
        &[RunStatus::Queued],
        RunStatus::Running,
        None,
    )
    .await
    .unwrap()
    .expect("queued to running");

    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let mut chat_ids = Vec::new();
    for key in ["chat-queued", "chat-running"] {
        let (chat, _) = store::create_run_and_message(
            &fx.registry,
            &ctx,
            convo.id,
            store::NewRun {
                profile: None,
                mode: RunMode::Ask,
                provider_id: None,
                model_id: None,
                step_budget: 16,
                tool_call_budget: 8,
                token_budget: None,
                deadline: None,
                idempotency_key: Some(key.to_string()),
            },
            store::NewMessage {
                run_id: None,
                role: "user",
                content: json!({"type": "text", "text": key}),
                context_refs: json!([]),
                attachment_ids: json!([]),
                model_id: None,
            },
        )
        .await
        .unwrap();
        chat_ids.push(chat.id);
    }
    store::transition_run(
        &fx.registry,
        &ctx,
        chat_ids[1],
        &[RunStatus::Queued],
        RunStatus::Running,
        None,
    )
    .await
    .unwrap()
    .expect("queued to running");

    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "UPDATE \"{}\".ai_runs SET started_at = NOW() - INTERVAL '1 hour', \
                 updated_at = NOW() - INTERVAL '1 hour'",
                fx.schema
            ),
        ))
        .await
        .unwrap();

    let plan = store::recover_after_boot(&fx.registry, &ctx, chrono::Utc::now())
        .await
        .unwrap();
    assert_eq!(
        plan.queued.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![chat_ids[0]],
        "only the chat run is re-executed"
    );
    assert_eq!(plan.interrupted, vec![chat_ids[1]]);

    let status = |id| {
        let registry = fx.registry.clone();
        let ctx = ctx.clone();
        async move { store::get_run(&registry, &ctx, id).await.unwrap().status }
    };
    assert_eq!(status(trigger_queued.id).await, RunStatus::Queued);
    assert_eq!(status(trigger_running.id).await, RunStatus::Running);
    assert_eq!(status(chat_ids[1]).await, RunStatus::Failed);
    assert_eq!(status(chat_ids[0]).await, RunStatus::Queued);
}

// ===========================================================================
// 2c-8: the owner's review list of automatic runs
// ===========================================================================

/// Park a trigger run the way the runner does, with raw SQL so the test pins
/// the listing and not the staging path: the run is `awaiting_approval` and
/// carries one proposal in `proposal_status`, created `age_minutes` ago.
async fn give_proposal(
    fx: &Fixture,
    run: &Run,
    proposal_status: &str,
    preview: Option<serde_json::Value>,
    expires_in_minutes: i64,
    age_minutes: i64,
) -> uuid::Uuid {
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    let tool_call = uuid::Uuid::new_v4();
    let proposal = uuid::Uuid::new_v4();
    let target = preview
        .map(|p| format!("'{}'::jsonb", json!({"preview": p})))
        .unwrap_or_else(|| "NULL".to_string());
    for sql in [
        format!(
            "INSERT INTO \"{s}\".ai_tool_calls (id, run_id, name, arguments, status) \
             VALUES ('{tool_call}', '{}', 'ap.draft_bill', '{{}}'::jsonb, 'awaiting_approval')",
            run.id,
            s = fx.schema
        ),
        format!(
            "INSERT INTO \"{s}\".ai_write_proposals (id, run_id, tool_call_id, tool, payload, \
             target, status, proposed_by_user_id, expires_at, created_at) \
             VALUES ('{proposal}', '{}', '{tool_call}', 'ap.draft_bill', '{{}}'::jsonb, {target}, \
             '{proposal_status}', '{}', NOW() + INTERVAL '{expires_in_minutes} minutes', \
             NOW() - INTERVAL '{age_minutes} minutes')",
            run.id,
            run.proposed_by_user_id,
            s = fx.schema
        ),
    ] {
        dedicated
            .execute(Statement::from_string(DbBackend::Postgres, sql))
            .await
            .unwrap();
    }
    proposal
}

async fn set_run_state(fx: &Fixture, run: &Run, status: &str, error: Option<&str>) {
    let dedicated = fx
        .registry
        .dedicated_tenant_pool_connection()
        .await
        .unwrap();
    let error = error
        .map(|code| {
            format!(
                "'{}'::jsonb",
                json!({"code": code, "message": "private detail"})
            )
        })
        .unwrap_or_else(|| "NULL".to_string());
    let finished = if matches!(status, "completed" | "failed") {
        "NOW()"
    } else {
        "NULL"
    };
    dedicated
        .execute(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "UPDATE \"{}\".ai_runs SET status = '{status}', error = {error}, \
                 finished_at = {finished}, updated_at = NOW() WHERE id = '{}'",
                fx.schema, run.id
            ),
        ))
        .await
        .unwrap();
}

async fn trigger_list(
    fx: &Fixture,
    ctx: &TenantContext,
    status: Option<RunStatus>,
    proposal_status: Option<ProposalStatus>,
) -> Vec<TriggerRunItem> {
    store::list_trigger_runs(
        &fx.registry,
        ctx,
        TriggerRunFilter {
            status,
            proposal_status,
            since: None,
        },
        50,
    )
    .await
    .unwrap()
}

// Validates: requirements 4.1 to 4.3 (visibility): the review list holds only
// the caller's own trigger runs, never a chat run and never another member's;
// the status and proposal-status filters narrow it; each row carries the kind,
// the pinned subject, the failure code (not its message) and the newest
// proposal's headline and expiry.
#[tokio::test]
async fn trigger_runs_list_is_owner_scoped_trigger_only_and_filterable() {
    let fx = setup("cpr_trigger_list").await;
    let ctx = fx.ctx(&["ledger:read"]);

    let (waiting, _) = new_trigger(
        &fx,
        &ctx,
        TriggerKind::DocumentRegistered,
        "agent.run:document:waiting",
        json!({"evidence_id": "e1", "evidence_version_id": "v1", "extraction_run_id": "x1"}),
    )
    .await;
    set_run_state(&fx, &waiting, "awaiting_approval", None).await;
    let waiting_proposal = give_proposal(
        &fx,
        &waiting,
        "pending",
        Some(json!({"headline": "Draft a bill for Acme", "amount": "10.0000"})),
        120,
        1,
    )
    .await;

    let (failed, _) = new_trigger(
        &fx,
        &ctx,
        TriggerKind::BankImportCommitted,
        "agent.run:bank:failed",
        json!({"import_id": "b1"}),
    )
    .await;
    set_run_state(&fx, &failed, "failed", Some("provider_unavailable")).await;

    let (lapsed, _) = new_trigger(
        &fx,
        &ctx,
        TriggerKind::DocumentRegistered,
        "agent.run:document:lapsed",
        json!({"evidence_version_id": "v2"}),
    )
    .await;
    set_run_state(&fx, &lapsed, "completed", None).await;
    give_proposal(
        &fx,
        &lapsed,
        "expired",
        Some(json!({"headline": "Draft a bill for Beta"})),
        -60,
        90,
    )
    .await;

    let (quiet, _) = new_trigger(
        &fx,
        &ctx,
        TriggerKind::DailySweep,
        "agent.run:daily:quiet",
        json!({"date": "2026-11-19"}),
    )
    .await;
    set_run_state(&fx, &quiet, "completed", None).await;

    // A chat run in the same tenant, and another member's trigger run.
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    store::create_run_and_message(
        &fx.registry,
        &ctx,
        convo.id,
        store::NewRun {
            profile: None,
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
            content: json!({"type": "text", "text": "hello"}),
            context_refs: json!([]),
            attachment_ids: json!([]),
            model_id: None,
        },
    )
    .await
    .unwrap();
    let other = fx.other_ctx(&["ledger:read"]);
    let (theirs, _) = new_trigger(
        &fx,
        &other,
        TriggerKind::DailySweep,
        "agent.run:daily:theirs",
        json!({"date": "2026-11-19"}),
    )
    .await;
    set_run_state(&fx, &theirs, "failed", Some("internal")).await;

    // Everything of the owner's, trigger-only, newest first.
    let all = trigger_list(&fx, &ctx, None, None).await;
    let ids: Vec<_> = all.iter().map(|i| i.run_id).collect();
    assert_eq!(ids, vec![quiet.id, lapsed.id, failed.id, waiting.id]);
    assert!(!ids.contains(&theirs.id));
    assert_eq!(fx.count("ai_runs").await, 6);

    // The other member sees only their own.
    let theirs_only = trigger_list(&fx, &other, None, None).await;
    assert_eq!(
        theirs_only.iter().map(|i| i.run_id).collect::<Vec<_>>(),
        vec![theirs.id]
    );

    // awaiting_approval: the pending proposal's headline and expiry ride along.
    let awaiting = trigger_list(&fx, &ctx, Some(RunStatus::AwaitingApproval), None).await;
    assert_eq!(awaiting.len(), 1);
    let item = &awaiting[0];
    assert_eq!(item.run_id, waiting.id);
    assert_eq!(item.conversation_id, waiting.conversation_id);
    assert_eq!(item.kind, TriggerKind::DocumentRegistered);
    assert_eq!(
        item.subject,
        Some(json!({"evidence_id": "e1", "evidence_version_id": "v1", "extraction_run_id": "x1"}))
    );
    let proposal = item.proposal.as_ref().expect("pending proposal");
    assert_eq!(proposal.id, waiting_proposal);
    assert_eq!(proposal.status, ProposalStatus::Pending);
    assert_eq!(proposal.headline.as_deref(), Some("Draft a bill for Acme"));
    let left = (proposal.expires_at.expect("expiry") - chrono::Utc::now()).num_minutes();
    assert!((118..=120).contains(&left), "expires in {left} minutes");

    // failed: the code is carried, the message is not.
    let failed_rows = trigger_list(&fx, &ctx, Some(RunStatus::Failed), None).await;
    assert_eq!(failed_rows.len(), 1);
    assert_eq!(failed_rows[0].run_id, failed.id);
    assert_eq!(
        failed_rows[0].error_code.as_deref(),
        Some("provider_unavailable")
    );
    assert!(failed_rows[0].proposal.is_none());
    assert!(
        !serde_json::to_string(&failed_rows[0])
            .unwrap()
            .contains("private detail"),
        "a failed run's message never leaves the server"
    );

    // completed lists both; narrowed to an expired proposal it is the lapsed one.
    let completed = trigger_list(&fx, &ctx, Some(RunStatus::Completed), None).await;
    assert_eq!(
        completed.iter().map(|i| i.run_id).collect::<Vec<_>>(),
        vec![quiet.id, lapsed.id]
    );
    let expired = trigger_list(
        &fx,
        &ctx,
        Some(RunStatus::Completed),
        Some(ProposalStatus::Expired),
    )
    .await;
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].run_id, lapsed.id);
    assert_eq!(
        expired[0].proposal.as_ref().unwrap().headline.as_deref(),
        Some("Draft a bill for Beta")
    );

    // `since` drops what last changed before it.
    let later = store::list_trigger_runs(
        &fx.registry,
        &ctx,
        TriggerRunFilter {
            since: Some(chrono::Utc::now() + chrono::Duration::hours(1)),
            ..TriggerRunFilter::default()
        },
        50,
    )
    .await
    .unwrap();
    assert!(later.is_empty());

    // Only the NEWEST proposal counts: a later approved proposal clears the
    // "expired unreviewed" reading of the same run.
    give_proposal(&fx, &lapsed, "approved", None, -30, 0).await;
    let expired_after = trigger_list(
        &fx,
        &ctx,
        Some(RunStatus::Completed),
        Some(ProposalStatus::Expired),
    )
    .await;
    assert!(expired_after.is_empty());
    let approved = trigger_list(&fx, &ctx, None, Some(ProposalStatus::Approved)).await;
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].proposal.as_ref().unwrap().headline, None);
}

// Validates: a tool's preview headline is bounded before it reaches the list,
// and the page limit is honoured and clamped.
#[tokio::test]
async fn trigger_runs_list_bounds_headlines_and_limits_the_page() {
    let fx = setup("cpr_trigger_list_bound").await;
    let ctx = fx.ctx(&["ledger:read"]);
    for i in 0..3 {
        let (run, _) = new_trigger(
            &fx,
            &ctx,
            TriggerKind::DocumentRegistered,
            &format!("agent.run:document:{i}"),
            json!({"evidence_version_id": format!("v{i}")}),
        )
        .await;
        set_run_state(&fx, &run, "awaiting_approval", None).await;
        give_proposal(
            &fx,
            &run,
            "pending",
            Some(json!({"headline": format!("  {}  ", "x".repeat(500))})),
            60,
            1,
        )
        .await;
    }
    let page = store::list_trigger_runs(&fx.registry, &ctx, TriggerRunFilter::default(), 2)
        .await
        .unwrap();
    assert_eq!(page.len(), 2);
    for item in &page {
        let headline = item.proposal.as_ref().unwrap().headline.clone().unwrap();
        assert_eq!(headline.chars().count(), 200);
        assert!(headline.chars().all(|c| c == 'x'));
    }
    // A zero or negative limit is clamped, not an error.
    let one = store::list_trigger_runs(&fx.registry, &ctx, TriggerRunFilter::default(), 0)
        .await
        .unwrap();
    assert_eq!(one.len(), 1);
}

// Validates: a person rates an assistant answer as themselves: one row per
// (message, person) that a second rating replaces and a clear removes; a
// question cannot be rated and a foreign person cannot rate, read or clear it.
#[tokio::test]
async fn feedback_is_upserted_cleared_and_owner_scoped() {
    let fx = setup("cpr_feedback").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let other = fx.other_ctx(&["copilot:write"]);
    let (engine, _m) =
        scripted_engine(&fx.registry, vec![AssistantContent::text("the answer")]).await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine
        .start_run(&ctx, convo.id, request("a question"))
        .await
        .unwrap();
    let run = settle(&fx.registry, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 50)
        .await
        .unwrap();
    let answer = messages.iter().find(|m| m.role == "assistant").unwrap().id;
    let question = messages.iter().find(|m| m.role == "user").unwrap().id;

    // Only an assistant answer can be rated.
    let on_question =
        store::put_feedback(&fx.registry, &ctx, question, FeedbackRating::Up, None).await;
    assert!(matches!(
        on_question,
        Err(core_lib::copilot::errors::CopilotStoreError::NotFound(_))
    ));

    let first = store::put_feedback(
        &fx.registry,
        &ctx,
        answer,
        FeedbackRating::Up,
        Some("helpful".to_string()),
    )
    .await
    .unwrap();
    assert_eq!(first.rating, FeedbackRating::Up);
    assert_eq!(first.comment.as_deref(), Some("helpful"));
    // A second rating replaces the first (still one row).
    let second = store::put_feedback(&fx.registry, &ctx, answer, FeedbackRating::Down, None)
        .await
        .unwrap();
    assert_eq!(second.rating, FeedbackRating::Down);
    assert_eq!(second.comment, None);
    assert_eq!(
        fx.count_where("ai_message_feedback", &format!("message_id = '{answer}'"))
            .await,
        1
    );
    let listed = store::list_feedback_for_conversation(&fx.registry, &ctx, convo.id)
        .await
        .unwrap();
    assert_eq!(
        listed,
        vec![Feedback {
            message_id: answer,
            rating: FeedbackRating::Down,
            comment: None,
        }]
    );

    // Another person in the workspace cannot rate, clear or read it.
    assert!(
        store::put_feedback(&fx.registry, &other, answer, FeedbackRating::Up, None)
            .await
            .is_err()
    );
    assert!(store::delete_feedback(&fx.registry, &other, answer)
        .await
        .is_err());
    assert!(
        store::list_feedback_for_conversation(&fx.registry, &other, convo.id)
            .await
            .unwrap()
            .is_empty()
    );

    // Clearing removes the row (and clearing again is fine).
    store::delete_feedback(&fx.registry, &ctx, answer)
        .await
        .unwrap();
    store::delete_feedback(&fx.registry, &ctx, answer)
        .await
        .unwrap();
    assert_eq!(fx.count("ai_message_feedback").await, 0);
}

// Validates: a retry answers the same question again as a new run (same mode,
// shape and message) without inserting a second user message; a repeat with the
// same key returns the same run; once a newer run exists the old one cannot be
// retried; and a foreign person cannot retry it.
#[tokio::test]
async fn retry_regenerates_the_answer_without_a_new_question() {
    let fx = setup("cpr_retry").await;
    let ctx = fx.ctx(&["copilot:write"]);
    let other = fx.other_ctx(&["copilot:write"]);
    let (engine, _m) = scripted_engine(
        &fx.registry,
        vec![
            AssistantContent::text("first answer"),
            AssistantContent::text("second answer"),
        ],
    )
    .await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let first = engine
        .start_run(&ctx, convo.id, request("explain my cash"))
        .await
        .unwrap();
    let first = settle(&fx.registry, &ctx, first.id).await;
    assert_eq!(first.status, RunStatus::Completed);
    assert!(first.user_message_id.is_some());

    let started = engine
        .start_retry(&ctx, first.id, Some("retry-1".to_string()))
        .await
        .unwrap();
    assert_ne!(started.id, first.id);
    assert_eq!(started.conversation_id, first.conversation_id);
    assert_eq!(started.retry_of_run_id, Some(first.id));
    assert_eq!(started.user_message_id, first.user_message_id);
    assert_eq!(started.mode, first.mode);
    let retry = settle(&fx.registry, &ctx, started.id).await;
    assert_eq!(retry.status, RunStatus::Completed);

    // The question stays single; both answers stay in history.
    let messages = store::list_messages(&fx.registry, &ctx, convo.id, 50)
        .await
        .unwrap();
    assert_eq!(messages.iter().filter(|m| m.role == "user").count(), 1);
    let answers: Vec<_> = messages
        .iter()
        .filter(|m| m.role == "assistant")
        .filter_map(|m| m.content.get("text").and_then(|t| t.as_str()))
        .collect();
    assert_eq!(answers.len(), 2);
    assert!(answers.contains(&"first answer") && answers.contains(&"second answer"));

    // The same key returns the same run, even though its source is no longer latest.
    let again = engine
        .start_retry(&ctx, first.id, Some("retry-1".to_string()))
        .await
        .unwrap();
    assert_eq!(again.id, retry.id);

    // Without that key the first run is no longer the latest: refused.
    let stale = engine.start_retry(&ctx, first.id, None).await;
    assert!(matches!(stale, Err(StartError::Conflict(_))), "{stale:?}");

    // Another person's retry of the latest run is indistinguishable from absent.
    let foreign = engine.start_retry(&other, retry.id, None).await;
    assert!(
        matches!(
            foreign,
            Err(StartError::Store(
                core_lib::copilot::errors::CopilotStoreError::NotFound(_)
            ))
        ),
        "{foreign:?}"
    );
    assert_eq!(fx.count("ai_runs").await, 2);
}

/// AI credits: a priced provider row in the global catalog (2 credits per 1k
/// prompt tokens, 6 per 1k completion tokens, multiplier 1.5).
async fn insert_priced_provider(fx: &Fixture) {
    fx.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.ai_providers \
             (id, code, kind, label, input_credits_per_1k, output_credits_per_1k, \
              credit_multiplier) \
             VALUES ('{}', 'meter-test', 'mock', 'Meter test', 2, 6, 1.5)",
            uuid::Uuid::new_v4()
        ))
        .await
        .unwrap();
}

// Settling is idempotent: a retried settle finds the debit, the balance moves
// once, and usage that arrives later is billed as a small adjustment so the
// run's total is always the price of all its tokens.
#[tokio::test]
async fn settling_a_run_twice_debits_it_once() {
    use core_lib::copilot::metering;
    let fx = setup("cpr_credit_settle").await;
    insert_priced_provider(&fx).await;
    let user = uuid::Uuid::new_v4();
    let usage = metering::RunUsage {
        run_id: uuid::Uuid::new_v4(),
        user_id: user,
        tenant_id: Some(fx.tenant),
        conversation_id: None,
        purpose: metering::PURPOSE_CHAT,
        provider: Some("meter-test".to_string()),
        model: Some("mock-model".to_string()),
        prompt_tokens: 1500,
        completion_tokens: 500,
    };

    // (1500/1000*2 + 500/1000*6) * 1.5 = 9 credits.
    let first = metering::settle_run(&fx.registry, &usage)
        .await
        .unwrap()
        .expect("a debit");
    let second = metering::settle_run(&fx.registry, &usage)
        .await
        .unwrap()
        .expect("the existing debit");
    assert_eq!(first.id, second.id);
    assert_eq!(metering::format_credits(&first.amount), "-9.000000");
    assert!(first.priced);
    let balance = metering::balance(&fx.registry, user).await.unwrap();
    assert_eq!(metering::format_credits(&balance), "91.000000");

    // 1000 more prompt tokens arrive after the debit: 2 * 1.5 = 3 more credits.
    let late = metering::RunUsage {
        prompt_tokens: 2500,
        ..usage.clone()
    };
    metering::settle_run(&fx.registry, &late).await.unwrap();
    metering::settle_run(&fx.registry, &late).await.unwrap();
    let balance = metering::balance(&fx.registry, user).await.unwrap();
    assert_eq!(metering::format_credits(&balance), "88.000000");
    let charge = metering::run_charge(&fx.registry, usage.run_id)
        .await
        .unwrap()
        .expect("charged");
    assert_eq!(metering::format_credits(&charge), "12.000000");
}

// A priced run is refused (HTTP 402 at the perimeter) once the balance is at
// zero, and nothing is created for it.
#[tokio::test]
async fn a_run_is_refused_when_the_account_is_out_of_credits() {
    use core_lib::copilot::metering;
    let fx = setup("cpr_credit_refuse").await;
    insert_priced_provider(&fx).await;
    let ctx = fx.ctx(&["copilot:write"]);
    let user = uuid::Uuid::parse_str(&ctx.user_id).unwrap();
    // Spend the whole signup grant.
    let grant = metering::grant(
        &fx.registry,
        user,
        "-100".parse().unwrap(),
        Some("test"),
        "test",
    )
    .await
    .unwrap();
    assert_eq!(metering::format_credits(&grant.balance_after), "0.000000");

    let settings = core_lib::copilot::lm::LMSettings {
        provider: core_lib::copilot::lm::PROVIDER_MOCK.to_string(),
        params: std::collections::BTreeMap::from([(
            core_lib::copilot::lm::PLATFORM_PROVIDER_CODE_PARAM.to_string(),
            "meter-test".to_string(),
        )]),
    };
    let engine = RunnerEngine::new(Arc::clone(&fx.registry), None, Fanout::default())
        .with_lm_settings(Arc::new(move || Some(settings.clone())));
    let convo = store::create_conversation(&fx.registry, &ctx, Some("t"))
        .await
        .unwrap();
    let refused = engine.start_run(&ctx, convo.id, request("hello")).await;
    assert!(
        matches!(
            refused,
            Err(core_lib::copilot::conversations::runner::StartError::InsufficientCredits)
        ),
        "{refused:?}"
    );
    assert_eq!(fx.count("ai_runs").await, 0);
}
