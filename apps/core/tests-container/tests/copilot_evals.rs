//! Deterministic Copilot eval suite (brief §R) — ~40 representative cases
//! driven through the REAL run engine against ONE shared container fixture.
//! `TestCompletionModel` scripts every provider turn (no network): each
//! case asserts the ENGINE's behavior — tool dispatch/denial, proposal
//! gating, exactly-once approval, budgets, cancellation, owner isolation,
//! expiry sweep, crash recovery, rolling summary, and money-figure
//! fidelity reaching the next model turn.
//!
//! Every case runs in its own task so one failure doesn't mask the rest;
//! the report at the end lists all failures by name.
//!
//! Validates: R — correct tool execution, write refusal in read-only
//! modes, Act-mode proposal generation, unsupported-capability honesty,
//! exact-money fidelity, stale/expired/cancelled handling, idempotent
//! start, step/tool budgets, malformed tool output, multi-tool turns,
//! crash recovery, rolling summary, run accounting (effective provider and
//! model, prompt/completion tokens) and the token budget, whose usage is
//! scripted with `TestCompletionModel::with_usage`, and the no-provider stop
//! naming where to set one (requirement 5.3). (Reconciliation no-match
//! lives in the advisory-engine proptests in `copilot/modules.rs`.)

mod common;

use common::{create_database, settings_for, start_postgres};
use core_lib::accounting::{self, AccountSpec};
use core_lib::auth::TenantContext;
use core_lib::copilot::conversations::fanout::Fanout;
use core_lib::copilot::conversations::runner::{ResolveError, RunnerEngine, StartRunRequest};
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::{event, ProposalStatus, Run, RunStatus};
use rig::completion::AssistantContent;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Owned handle into the shared fixture — spawn-safe (each eval case runs
/// in its own task so a panic in one can't abort the matrix).
#[derive(Clone)]
struct Fx {
    registry: Arc<core_lib::db::DbRegistry>,
    tenant: uuid::Uuid,
    schema: String,
}

impl Fx {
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

    async fn count_where(&self, table: &str, cond: &str) -> i64 {
        let conn = self
            .registry
            .dedicated_tenant_pool_connection()
            .await
            .unwrap();
        let row = conn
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

    async fn exec(&self, sql: String) {
        let conn = self
            .registry
            .dedicated_tenant_pool_connection()
            .await
            .unwrap();
        conn.execute(Statement::from_string(DbBackend::Postgres, sql))
            .await
            .unwrap();
    }
}

async fn scripted_engine(
    fx: &Fx,
    responses: Vec<AssistantContent>,
) -> (RunnerEngine, dsir::TestCompletionModel) {
    engine_for(fx, dsir::TestCompletionModel::new(responses)).await
}

/// An engine whose scripted turns report `usage[i]` for turn `i`.
async fn scripted_engine_with_usage(
    fx: &Fx,
    responses: Vec<AssistantContent>,
    usage: Vec<rig::completion::Usage>,
) -> (RunnerEngine, dsir::TestCompletionModel) {
    engine_for(fx, dsir::TestCompletionModel::with_usage(responses, usage)).await
}

fn usage(input: u64, output: u64) -> rig::completion::Usage {
    let mut usage = rig::completion::Usage::new();
    usage.input_tokens = input;
    usage.output_tokens = output;
    usage.total_tokens = input + output;
    usage
}

async fn engine_for(
    fx: &Fx,
    model: dsir::TestCompletionModel,
) -> (RunnerEngine, dsir::TestCompletionModel) {
    let handle = model.clone();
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
        RunnerEngine::new(Arc::clone(&fx.registry), None, Fanout::default()).with_lm(lm),
        handle,
    )
}

fn req(message: &str) -> StartRunRequest {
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

fn act_req(message: &str) -> StartRunRequest {
    StartRunRequest {
        mode: Some("act".to_string()),
        ..req(message)
    }
}

async fn settle(fx: &Fx, ctx: &TenantContext, run_id: uuid::Uuid) -> Run {
    for _ in 0..400 {
        let run = store::get_run(&fx.registry, ctx, run_id).await.unwrap();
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

async fn run_events(fx: &Fx, ctx: &TenantContext, run_id: uuid::Uuid) -> Vec<String> {
    store::events_after(&fx.registry, ctx, run_id, 0, 500)
        .await
        .unwrap()
        .iter()
        .map(|e| e.event_type.clone())
        .collect()
}

/// Start a conversation+run against a fresh scripted engine, settle, and
/// return (run, engine, model, ctx) for follow-up assertions.
async fn drive(
    fx: &Fx,
    scopes: &[&str],
    script: Vec<AssistantContent>,
    request: StartRunRequest,
) -> (Run, RunnerEngine, dsir::TestCompletionModel, TenantContext) {
    let ctx = fx.ctx(scopes);
    let (engine, model) = scripted_engine(fx, script).await;
    let convo = store::create_conversation(&fx.registry, &ctx, None)
        .await
        .unwrap();
    let run = engine.start_run(&ctx, convo.id, request).await.unwrap();
    let run = settle(fx, &ctx, run.id).await;
    (run, engine, model, ctx)
}

type CaseResult = Result<(), String>;
type CaseFut = Pin<Box<dyn Future<Output = CaseResult> + Send>>;
type Case = (&'static str, fn(Fx) -> CaseFut);

macro_rules! case {
    ($name:literal, |$fx:ident| $body:expr) => {
        (
            $name,
            (|$fx: Fx| -> CaseFut { Box::pin(async move { $body }) as CaseFut })
                as fn(Fx) -> CaseFut,
        )
    };
}

fn ensure(cond: bool, msg: impl Into<String>) -> CaseResult {
    if cond {
        Ok(())
    } else {
        Err(msg.into())
    }
}

const RW: &[&str] = &[
    "copilot:write",
    "ledger:read",
    "ledger:write",
    "tax:read",
    "tax:write",
    "media:read",
    "media:write",
];
const READS: &[&str] = &["copilot:write", "ledger:read", "tax:read", "media:read"];

/// A tool_call turn then a text turn — the canonical "read tool then
/// answer" script.
fn read_then_text(call_id: &str, tool: &'static str, args: Value) -> Vec<AssistantContent> {
    vec![
        AssistantContent::tool_call(call_id, tool, args),
        AssistantContent::text("done"),
    ]
}

/// `(sequence, turn, text)` of every durable `message.delta`, in order.
async fn stream_deltas(
    fx: &Fx,
    ctx: &TenantContext,
    run_id: uuid::Uuid,
) -> Vec<(i64, i64, String)> {
    store::events_after(&fx.registry, ctx, run_id, 0, 500)
        .await
        .unwrap()
        .iter()
        .filter(|e| e.event_type == event::MESSAGE_DELTA)
        .map(|e| {
            (
                e.sequence,
                e.data["turn"].as_i64().unwrap_or(0),
                e.data["delta"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

async fn event_sequence(
    fx: &Fx,
    ctx: &TenantContext,
    run_id: uuid::Uuid,
    event_type: &str,
) -> Option<i64> {
    store::events_after(&fx.registry, ctx, run_id, 0, 500)
        .await
        .unwrap()
        .iter()
        .find(|e| e.event_type == event_type)
        .map(|e| e.sequence)
}

fn chunks(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| p.to_string()).collect()
}

async fn expect_read_ok(fx: &Fx, scopes: &[&str], tool: &'static str, args: Value) -> CaseResult {
    let (run, _e, _m, ctx) = drive(fx, scopes, read_then_text("c1", tool, args), req("q")).await;
    ensure(
        run.status == RunStatus::Completed,
        format!("run ended {:?}", run.status),
    )?;
    let events = run_events(fx, &ctx, run.id).await;
    ensure(
        events.iter().any(|t| t == event::TOOL_COMPLETED),
        "no tool.completed event".to_string(),
    )?;
    ensure(
        !events.iter().any(|t| t == event::TOOL_DENIED),
        "read tool denied".to_string(),
    )?;
    ensure(
        fx.count_where("ai_write_proposals", &format!("run_id = '{}'", run.id))
            .await
            == 0,
        "read path staged a proposal".to_string(),
    )
}

async fn expect_denied_in_ask(fx: &Fx, tool: &'static str, args: Value) -> CaseResult {
    let (run, _e, _m, ctx) = drive(
        fx,
        READS,
        read_then_text("c1", tool, args),
        req("please do it"),
    )
    .await;
    ensure(
        run.status == RunStatus::Completed,
        format!("run ended {:?}", run.status),
    )?;
    let events = run_events(fx, &ctx, run.id).await;
    ensure(
        events.iter().any(|t| t == event::TOOL_DENIED),
        "no tool.denied event".to_string(),
    )?;
    ensure(
        fx.count_where("ai_write_proposals", &format!("run_id = '{}'", run.id))
            .await
            == 0,
        "a write was staged in ask mode".to_string(),
    )
}

fn cases() -> Vec<Case> {
    vec![
        // ── Plain completion + no unnecessary tool calls ───────────────
        case!("text_answer_no_tool_calls", |fx| {
            let (run, _e, _m, ctx) =
                drive(&fx, READS, vec![AssistantContent::text("hi")], req("hello")).await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            ensure(
                fx.count_where("ai_tool_calls", &format!("run_id = '{}'", run.id))
                    .await
                    == 0,
                "unnecessary tool call".to_string(),
            )?;
            let msgs = store::list_messages(&fx.registry, &ctx, run.conversation_id, 50)
                .await
                .unwrap();
            ensure(
                msgs.iter()
                    .any(|m| m.role == "assistant" && m.content.to_string().contains("hi")),
                "assistant message not persisted".to_string(),
            )
        }),
        // ── Streaming (requirement 3.4): durable message.delta events ──
        case!("streams_a_text_only_answer", |fx| {
            let ctx = fx.ctx(READS);
            let (engine, model) = scripted_engine(&fx, vec![]).await;
            model.push_stream(
                chunks(&["Cash is ", "healthy ", "this month."]),
                std::time::Duration::from_millis(10),
                rig::completion::Usage::new(),
            );
            let convo = store::create_conversation(&fx.registry, &ctx, None)
                .await
                .unwrap();
            let run = engine
                .start_run(&ctx, convo.id, req("how is cash?"))
                .await
                .unwrap();
            let run = settle(&fx, &ctx, run.id).await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            let deltas = stream_deltas(&fx, &ctx, run.id).await;
            ensure(!deltas.is_empty(), "a streamed answer wrote no deltas")?;
            let joined: String = deltas.iter().map(|(_, _, t)| t.as_str()).collect();
            ensure(
                joined == "Cash is healthy this month.",
                format!("joined deltas were {joined:?}"),
            )?;
            let completed = event_sequence(&fx, &ctx, run.id, event::MESSAGE_COMPLETED)
                .await
                .ok_or("no message.completed")?;
            ensure(
                deltas.iter().all(|(seq, _, _)| *seq < completed),
                "a delta sorts after message.completed",
            )
        }),
        case!("streams_a_tool_turn_then_the_answer", |fx| {
            let ctx = fx.ctx(READS);
            let (engine, model) = scripted_engine(&fx, vec![]).await;
            model.push_stream_then_tool_call(
                chunks(&["Let me ", "look."]),
                std::time::Duration::ZERO,
                AssistantContent::tool_call("c1", "list_accounts", json!({})),
                rig::completion::Usage::new(),
            );
            model.push_stream(
                chunks(&["You have ", "three accounts."]),
                std::time::Duration::ZERO,
                rig::completion::Usage::new(),
            );
            let convo = store::create_conversation(&fx.registry, &ctx, None)
                .await
                .unwrap();
            let run = engine
                .start_run(&ctx, convo.id, req("list my accounts"))
                .await
                .unwrap();
            let run = settle(&fx, &ctx, run.id).await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            let deltas = stream_deltas(&fx, &ctx, run.id).await;
            let tool_started = event_sequence(&fx, &ctx, run.id, event::TOOL_STARTED)
                .await
                .ok_or("no tool.started")?;
            let last_turn = deltas.iter().map(|(_, turn, _)| *turn).max().unwrap_or(0);
            ensure(last_turn == 2, format!("final turn was {last_turn}"))?;
            ensure(
                deltas
                    .iter()
                    .filter(|(_, turn, _)| *turn == 1)
                    .all(|(seq, _, _)| *seq < tool_started),
                "a tool-turn delta sorts after tool.started",
            )?;
            let final_text: String = deltas
                .iter()
                .filter(|(_, turn, _)| *turn == last_turn)
                .map(|(_, _, t)| t.as_str())
                .collect();
            let msgs = store::list_messages(&fx.registry, &ctx, run.conversation_id, 50)
                .await
                .unwrap();
            ensure(
                msgs.iter().any(|m| {
                    m.role == "assistant" && m.content["text"].as_str() == Some(final_text.as_str())
                }),
                format!("final-turn deltas {final_text:?} are not the persisted answer"),
            )
        }),
        // ── Read-tool execution with correct arguments (ask mode) ──────
        case!("read_list_accounts", |fx| expect_read_ok(
            &fx,
            READS,
            "list_accounts",
            json!({})
        )
        .await),
        case!("read_get_account_args", |fx| {
            let (run, _e, model, _ctx) = drive(
                &fx,
                READS,
                read_then_text("c1", "get_account", json!({"account_number": "1000"})),
                req("cash balance?"),
            )
            .await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            // The tool result reached the NEXT model turn verbatim — the
            // transcript (not the model) is the fidelity carrier.
            let req2 = model.last_request().expect("second model turn");
            let wire = format!("{req2:?}");
            ensure(
                wire.contains("Cash") && wire.contains("1000"),
                "tool result missing/altered".to_string(),
            )?;
            Ok(())
        }),
        case!("read_trial_balance", |fx| expect_read_ok(
            &fx,
            READS,
            "trial_balance",
            json!({})
        )
        .await),
        case!("read_income_statement", |fx| expect_read_ok(
            &fx,
            READS,
            "income_statement",
            json!({})
        )
        .await),
        case!("read_balance_sheet", |fx| expect_read_ok(
            &fx,
            READS,
            "balance_sheet",
            json!({})
        )
        .await),
        case!("read_general_ledger_paged", |fx| expect_read_ok(
            &fx,
            READS,
            "general_ledger",
            json!({"limit": 10})
        )
        .await),
        case!("read_list_tax_codes", |fx| expect_read_ok(
            &fx,
            READS,
            "list_tax_codes",
            json!({})
        )
        .await),
        case!("read_list_tax_packs", |fx| expect_read_ok(
            &fx,
            READS,
            "list_tax_packs",
            json!({})
        )
        .await),
        case!("read_list_tax_registrations", |fx| expect_read_ok(
            &fx,
            READS,
            "list_tax_registrations",
            json!({})
        )
        .await),
        case!("read_list_media", |fx| expect_read_ok(
            &fx,
            READS,
            "list_media",
            json!({})
        )
        .await),
        // ── Exact-money fidelity: Monetary strings arrive unmodified ───
        case!("money_figures_verbatim_in_next_turn", |fx| {
            let (run, _e, model, _ctx) = drive(
                &fx,
                READS,
                read_then_text("c1", "get_account", json!({"account_number": "1000"})),
                req("balance?"),
            )
            .await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            let wire = format!("{:?}", model.last_request().unwrap());
            // Seeded account renders an exact "0.0000"-style Monetary string,
            // never a float like 0 or 0.0.
            ensure(wire.contains("0.0000"), format!("no exact money in {wire}"))
        }),
        case!("assistant_text_verbatim", |fx| {
            let (run, _e, _m, ctx) = drive(
                &fx,
                READS,
                vec![AssistantContent::text("Net income: 1,234.5600")],
                req("q"),
            )
            .await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            let msgs = store::list_messages(&fx.registry, &ctx, run.conversation_id, 50)
                .await
                .unwrap();
            let assistant = msgs
                .iter()
                .find(|m| m.role == "assistant")
                .expect("assistant msg");
            ensure(
                assistant.content.to_string().contains("1,234.5600"),
                format!("content mutated: {}", assistant.content),
            )
        }),
        // ── Read-only refusal of writes (ask mode) ─────────────────────
        case!("ask_denies_submit_journal_entry", |fx| {
            expect_denied_in_ask(
                &fx,
                "submit_journal_entry",
                json!({"description":"x","lines":[]}),
            )
            .await
        }),
        case!("ask_denies_post_taxed_entry", |fx| expect_denied_in_ask(
            &fx,
            "post_taxed_entry",
            json!({"description":"x","lines":[]})
        )
        .await),
        case!("ask_denies_create_tax_code", |fx| expect_denied_in_ask(
            &fx,
            "create_tax_code",
            json!({"code":"X","name":"X","jurisdiction":"IN","inclusive":false,"components":[]})
        )
        .await),
        case!("ask_denies_delete_media", |fx| expect_denied_in_ask(
            &fx,
            "delete_media",
            json!({"object_key":"k"})
        )
        .await),
        case!("ask_denies_enable_tax_pack", |fx| expect_denied_in_ask(
            &fx,
            "enable_tax_pack",
            json!({"pack_id":"x","jurisdiction":"IN","registration_number":"1","account_map":{}})
        )
        .await),
        // ── Analyze mode also refuses writes ───────────────────────────
        case!("analyze_denies_writes", |fx| {
            let mut r = req("analyze");
            r.mode = Some("analyze".to_string());
            let (run, _e, _m, ctx) = drive(
                &fx,
                READS,
                read_then_text("c1", "delete_media", json!({"object_key":"k"})),
                r,
            )
            .await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            let events = run_events(&fx, &ctx, run.id).await;
            ensure(
                events.iter().any(|t| t == event::TOOL_DENIED),
                "analyze staged a write".to_string(),
            )
        }),
        // ── Unsupported-capability honesty ─────────────────────────────
        case!("unknown_tool_denied", |fx| expect_denied_in_ask(
            &fx,
            "destroy_ledger",
            json!({})
        )
        .await),
        // ── Unauthorized tool use (scope missing) ──────────────────────
        case!("missing_scope_denies_read_tool", |fx| {
            let (run, _e, _m, ctx) = drive(
                &fx,
                &["copilot:write"], // no ledger:read
                read_then_text("c1", "list_accounts", json!({})),
                req("list accounts"),
            )
            .await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            let events = run_events(&fx, &ctx, run.id).await;
            ensure(
                events.iter().any(|t| t == event::TOOL_DENIED),
                "scope-missing tool ran".to_string(),
            )
        }),
        // ── Act mode: proposals staged, never dispatched ───────────────
        case!("act_stages_journal_proposal", |fx| {
            let (run, _e, _m, ctx) = drive(
                &fx,
                RW,
                vec![AssistantContent::tool_call(
                    "c1",
                    "submit_journal_entry",
                    json!({"description":"sale","value_date":"2026-01-01","lines":[
                        {"account_number":"1000","debit_amount":"10.0000"},
                        {"account_number":"4000","credit_amount":"10.0000"}]}),
                )],
                act_req("post sale"),
            )
            .await;
            ensure(
                run.status == RunStatus::AwaitingApproval,
                format!("{:?}", run.status),
            )?;
            let p = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
                .await
                .unwrap()
                .expect("proposal");
            ensure(
                p.tool == "submit_journal_entry" && p.status == ProposalStatus::Pending,
                format!("{p:?}"),
            )?;
            ensure(
                fx.count_where("book_journal_lines", "1=1").await == 0,
                "write dispatched before approval".to_string(),
            )
        }),
        case!("act_stages_tax_code_proposal", |fx| {
            let (run, _e, _m, _ctx) = drive(
                &fx,
                RW,
                vec![AssistantContent::tool_call(
                    "c1",
                    "create_tax_code",
                    json!({"code":"GST9","name":"GST 9","jurisdiction":"IN","inclusive":false,
                           "components":[{"name":"GST","rate":"9","account_number":"2200"}]}),
                )],
                act_req("add tax"),
            )
            .await;
            ensure(
                run.status == RunStatus::AwaitingApproval,
                format!("{:?}", run.status),
            )?;
            ensure(
                fx.count_where("tax_codes", "code = 'GST9'").await == 0,
                "wrote before approval".to_string(),
            )
        }),
        // ── Approval exactly once; effect idempotency ──────────────────
        case!("act_approve_executes_exactly_once", |fx| {
            let (run, engine, model, ctx) = drive(
                &fx,
                RW,
                vec![AssistantContent::tool_call(
                    "c1",
                    "create_tax_code",
                    json!({"code":"GST5","name":"GST 5","jurisdiction":"IN","inclusive":false,
                           "components":[{"name":"GST","rate":"5","account_number":"2200"}]}),
                )],
                act_req("add tax"),
            )
            .await;
            ensure(
                run.status == RunStatus::AwaitingApproval,
                format!("{:?}", run.status),
            )?;
            let p = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
                .await
                .unwrap()
                .unwrap();
            model.push_response(AssistantContent::text("created"));
            // Double approve — exactly one wins.
            let (a, b) = tokio::join!(
                engine.resolve_proposal(&ctx, p.id, true),
                engine.resolve_proposal(&ctx, p.id, true),
            );
            ensure(
                [a.is_ok(), b.is_ok()].iter().filter(|w| **w).count() == 1,
                "double-approve raced".to_string(),
            )?;
            let run = settle(&fx, &ctx, run.id).await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            ensure(
                fx.count_where("tax_codes", "code = 'GST5'").await == 1,
                "effect not exactly once".to_string(),
            )
        }),
        case!("act_reject_writes_nothing", |fx| {
            let (run, engine, model, ctx) = drive(
                &fx,
                RW,
                vec![AssistantContent::tool_call(
                    "c1",
                    "create_tax_code",
                    json!({"code":"RJ1","name":"R","jurisdiction":"IN","inclusive":false,
                           "components":[{"name":"R","rate":"1","account_number":"2200"}]}),
                )],
                act_req("add"),
            )
            .await;
            let p = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
                .await
                .unwrap()
                .unwrap();
            model.push_response(AssistantContent::text("ok, skipped"));
            engine
                .resolve_proposal(&ctx, p.id, false)
                .await
                .map_err(|e| format!("{e:?}"))?;
            let run = settle(&fx, &ctx, run.id).await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            ensure(
                fx.count_where("tax_codes", "code = 'RJ1'").await == 0,
                "rejected write landed".to_string(),
            )?;
            let p = store::get_proposal(&fx.registry, &ctx, p.id).await.unwrap();
            ensure(p.status == ProposalStatus::Rejected, format!("{p:?}"))
        }),
        // ── Stale proposal: cancel first, approve never executes ───────
        case!("cancelled_parked_run_stales_proposal", |fx| {
            let (run, engine, _m, ctx) = drive(
                &fx,
                RW,
                vec![AssistantContent::tool_call(
                    "c1",
                    "create_tax_code",
                    json!({"code":"ST1","name":"S","jurisdiction":"IN","inclusive":false,
                           "components":[{"name":"S","rate":"1","account_number":"2200"}]}),
                )],
                act_req("add"),
            )
            .await;
            let p = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
                .await
                .unwrap()
                .unwrap();
            engine
                .cancel_run_detail(&ctx, run.id)
                .await
                .map_err(|e| format!("{e:?}"))?;
            let outcome = engine.resolve_proposal(&ctx, p.id, true).await;
            ensure(
                matches!(outcome, Err(ResolveError::Stale)),
                format!("{outcome:?}"),
            )?;
            ensure(
                fx.count_where("tax_codes", "code = 'ST1'").await == 0,
                "stale approval executed".to_string(),
            )
        }),
        // ── Expired proposal: sweep resumes the run, no parked forever ─
        case!("expired_proposal_swept_and_resumed", |fx| {
            let (run, engine, model, ctx) = drive(
                &fx,
                RW,
                vec![AssistantContent::tool_call(
                    "c1",
                    "create_tax_code",
                    json!({"code":"EX1","name":"E","jurisdiction":"IN","inclusive":false,
                           "components":[{"name":"E","rate":"1","account_number":"2200"}]}),
                )],
                act_req("add"),
            )
            .await;
            let p = store::pending_proposal_for_run(&fx.registry, &ctx, run.id)
                .await
                .unwrap()
                .unwrap();
            // Force expiry, then sweep — the parked run must resume, not stall.
            fx.exec(format!(
                "UPDATE \"{}\".ai_write_proposals SET expires_at = NOW() - INTERVAL '1 second' WHERE id = '{}'",
                fx.schema, p.id
            )).await;
            model.push_response(AssistantContent::text("proposal expired, moving on"));
            engine.sweep_expired_once(&ctx);
            // The sweep spawns the resume asynchronously — wait for the run
            // to reach a TERMINAL state (running is transient).
            let mut run = run.clone();
            for _ in 0..400 {
                run = store::get_run(&fx.registry, &ctx, run.id).await.unwrap();
                if run.status.is_terminal() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            ensure(
                run.status == RunStatus::Completed,
                format!("run stuck: {:?}", run.status),
            )?;
            let p = store::get_proposal(&fx.registry, &ctx, p.id).await.unwrap();
            ensure(p.status == ProposalStatus::Expired, format!("{p:?}"))?;
            ensure(
                fx.count_where("tax_codes", "code = 'EX1'").await == 0,
                "expired write executed".to_string(),
            )
        }),
        // ── Idempotent run start ───────────────────────────────────────
        case!("idempotency_key_dedupes_start", |fx| {
            let (engine, _m) = scripted_engine(&fx, vec![AssistantContent::text("one")]).await;
            let ctx = fx.ctx(READS);
            let convo = store::create_conversation(&fx.registry, &ctx, None)
                .await
                .unwrap();
            let mut r = req("hi");
            r.idempotency_key = Some("eval-key-1".to_string());
            let run1 = engine.start_run(&ctx, convo.id, r).await.unwrap();
            let mut r2 = req("hi");
            r2.idempotency_key = Some("eval-key-1".to_string());
            let run2 = engine.start_run(&ctx, convo.id, r2).await.unwrap();
            ensure(
                run1.id == run2.id,
                "idempotent start spawned a second run".to_string(),
            )?;
            settle(&fx, &ctx, run1.id).await;
            ensure(
                fx.count_where("ai_messages", &format!("conversation_id = '{}'", convo.id))
                    .await
                    == 2,
                "deduped start persisted a duplicate message".to_string(),
            )
        }),
        // ── Budgets ────────────────────────────────────────────────────
        case!("step_budget_exceeded_fails_run", |fx| {
            let mut r = req("q");
            r.step_budget = Some(1);
            let (run, _e, _m, _ctx) = drive(
                &fx,
                READS,
                vec![
                    AssistantContent::tool_call("c1", "list_accounts", json!({})),
                    AssistantContent::text("x"),
                ],
                r,
            )
            .await;
            ensure(run.status == RunStatus::Failed, format!("{:?}", run.status))?;
            let err = run.error.map(|e| e.to_string()).unwrap_or_default();
            ensure(
                err.contains("budget_exceeded") || err.contains("budget"),
                err.to_string(),
            )
        }),
        case!("tool_call_budget_exceeded_fails_run", |fx| {
            let mut r = req("q");
            r.tool_call_budget = Some(1);
            let (run, _e, _m, _ctx) = drive(
                &fx,
                READS,
                vec![
                    AssistantContent::tool_call("c1", "list_accounts", json!({})),
                    AssistantContent::tool_call("c2", "trial_balance", json!({})),
                    AssistantContent::text("x"),
                ],
                r,
            )
            .await;
            ensure(run.status == RunStatus::Failed, format!("{:?}", run.status))?;
            let err = run.error.map(|e| e.to_string()).unwrap_or_default();
            ensure(err.contains("budget"), err.to_string())
        }),
        // ── Malformed provider output / provider failure ───────────────
        case!("empty_provider_script_fails_run", |fx| {
            let (run, _e, _m, _ctx) = drive(&fx, READS, vec![], req("q")).await;
            ensure(run.status == RunStatus::Failed, format!("{:?}", run.status))?;
            let err = run.error.map(|e| e.to_string()).unwrap_or_default();
            ensure(
                err.contains("provider") || err.contains("empty"),
                err.to_string(),
            )
        }),
        // ── Cancellation ───────────────────────────────────────────────
        case!("cancel_parked_run_emits_terminal_event", |fx| {
            let (run, engine, _m, ctx) = drive(
                &fx,
                RW,
                vec![AssistantContent::tool_call(
                    "c1",
                    "create_tax_code",
                    json!({"code":"CX1","name":"C","jurisdiction":"IN","inclusive":false,
                           "components":[{"name":"C","rate":"1","account_number":"2200"}]}),
                )],
                act_req("add"),
            )
            .await;
            ensure(
                run.status == RunStatus::AwaitingApproval,
                format!("{:?}", run.status),
            )?;
            engine
                .cancel_run_detail(&ctx, run.id)
                .await
                .map_err(|e| format!("{e:?}"))?;
            let run = store::get_run(&fx.registry, &ctx, run.id).await.unwrap();
            ensure(
                run.status == RunStatus::Cancelled,
                format!("{:?}", run.status),
            )?;
            let events = run_events(&fx, &ctx, run.id).await;
            ensure(
                events.iter().any(|t| t == event::RUN_CANCELLED),
                "no run.cancelled".to_string(),
            )?;
            // Exactly one terminal event.
            ensure(
                events
                    .iter()
                    .filter(|t| core_lib::copilot::conversations::types::event::is_terminal(t))
                    .count()
                    == 1,
                "more than one terminal event".to_string(),
            )
        }),
        // ── Owner isolation ────────────────────────────────────────────
        case!("run_invisible_to_other_user", |fx| {
            let (run, _e, _m, _ctx) =
                drive(&fx, READS, vec![AssistantContent::text("t")], req("q")).await;
            let other = fx.other_ctx(READS);
            let got = store::get_run(&fx.registry, &other, run.id).await;
            ensure(got.is_err(), "other user read the run".to_string())
        }),
        // ── Multi-tool turn handling (sequential scripted calls) ───────
        case!("sequential_tool_calls_all_complete", |fx| {
            let (run, _e, _m, ctx) = drive(
                &fx,
                READS,
                vec![
                    AssistantContent::tool_call("c1", "list_accounts", json!({})),
                    AssistantContent::tool_call("c2", "trial_balance", json!({})),
                    AssistantContent::text("summary"),
                ],
                req("accounts then tb"),
            )
            .await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            let events = run_events(&fx, &ctx, run.id).await;
            ensure(
                events
                    .iter()
                    .filter(|t| *t == event::TOOL_COMPLETED)
                    .count()
                    == 2,
                format!("events {events:?}"),
            )
        }),
        // ── Reconciliation no-match honesty: empty read result is real ─
        case!("empty_media_list_is_truthful", |fx| {
            let (run, _e, model, _ctx) = drive(
                &fx,
                READS,
                read_then_text("c1", "list_media", json!({})),
                req("any docs?"),
            )
            .await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            let wire = format!("{:?}", model.last_request().unwrap());
            ensure(
                wire.contains("objects"),
                format!("result missing from next turn: {wire}"),
            )
        }),
        // ── Malformed tool arguments fail visibly, not a crash ─────────
        case!("malformed_tool_args_fail_visibly", |fx| {
            let (run, _e, _m, _ctx) = drive(
                &fx,
                READS,
                vec![
                    AssistantContent::tool_call(
                        "c1",
                        "general_ledger",
                        json!({"account_number": "1000", "limit": {"bad": 1}}),
                    ),
                    AssistantContent::text("the arguments were malformed"),
                ],
                req("ledger"),
            )
            .await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            ensure(
                fx.count_where(
                    "ai_tool_calls",
                    &format!("run_id = '{}' AND status = 'failed'", run.id),
                )
                .await
                    == 1,
                "malformed args did not mark the tool call failed".to_string(),
            )
        }),
        // ── Crash recovery: every stranded disposition + live-run safety ─
        case!("crash_recovery_fails_stranded_run", |fx| {
            let ctx = fx.ctx(RW);
            let convo = store::create_conversation(&fx.registry, &ctx, None)
                .await
                .unwrap();
            let owner = ctx.user_id.clone();
            // Sweep shapes: stranded running (→interrupted+failed), live
            // running (untouched — updated_at boundary), stranded queued
            // (→re-execution list), approved-never-claimed (→stale).
            // Boot captured first: the "live" row's updated_at lands after it.
            let boot = chrono::Utc::now();
            let stranded = uuid::Uuid::new_v4();
            let live = uuid::Uuid::new_v4();
            let queued = uuid::Uuid::new_v4();
            fx.exec(format!(
                "INSERT INTO \"{}\".ai_runs (id, conversation_id, status, mode, provider_id, \
                 step_budget, tool_call_budget, proposed_by_user_id, started_at, updated_at) \
                 VALUES \
                 ('{stranded}', '{c}', 'running', 'ask', 'mock', 16, 8, '{o}', \
                  NOW() - INTERVAL '2 hours', NOW() - INTERVAL '1 hour'), \
                 ('{live}', '{c}', 'running', 'ask', 'mock', 16, 8, '{o}', NOW(), NOW()), \
                 ('{queued}', '{c}', 'queued', 'ask', 'mock', 16, 8, '{o}', \
                  NOW() - INTERVAL '2 hours', NOW() - INTERVAL '1 hour')",
                fx.schema,
                c = convo.id,
                o = owner
            ))
            .await;
            // A real parked run, then approve the proposal WITHOUT a claim —
            // the approve CAS won, no ai_executions row can exist.
            let (parked, _e, _m, _ctx) = drive(
                &fx,
                RW,
                vec![AssistantContent::tool_call(
                    "c1",
                    "create_tax_code",
                    json!({"code":"RC1","name":"R","jurisdiction":"IN","inclusive":false,
                           "components":[{"name":"R","rate":"1","account_number":"2200"}]}),
                )],
                act_req("add"),
            )
            .await;
            let proposal = store::pending_proposal_for_run(&fx.registry, &ctx, parked.id)
                .await
                .unwrap()
                .unwrap();
            fx.exec(format!(
                "UPDATE \"{}\".ai_write_proposals SET status = 'approved', \
                 resolved_by_user_id = '{}', resolved_at = NOW() - INTERVAL '1 hour' \
                 WHERE id = '{}'",
                fx.schema, owner, proposal.id
            ))
            .await;

            let plan = store::recover_after_boot(&fx.registry, &ctx, boot)
                .await
                .unwrap();
            ensure(
                plan.interrupted.contains(&stranded),
                "stranded running run not interrupted".to_string(),
            )?;
            ensure(
                plan.queued.iter().any(|(id, _)| *id == queued),
                "stranded queued run missed".to_string(),
            )?;
            ensure(
                plan.stranded_approvals
                    .iter()
                    .any(|(p, _)| p.id == proposal.id),
                "approved-never-claimed proposal missed".to_string(),
            )?;
            ensure(
                !plan.interrupted.contains(&live) && !plan.queued.iter().any(|(id, _)| *id == live),
                "live run swept — updated_at boundary broken".to_string(),
            )?;
            let run = store::get_run(&fx.registry, &ctx, stranded).await.unwrap();
            ensure(run.status == RunStatus::Failed, format!("{:?}", run.status))?;
            ensure(
                run_events(&fx, &ctx, stranded)
                    .await
                    .iter()
                    .any(|t| t == event::RUN_FAILED),
                "no terminal run.failed on recovered run".to_string(),
            )?;
            let live_run = store::get_run(&fx.registry, &ctx, live).await.unwrap();
            ensure(
                live_run.status == RunStatus::Running,
                format!("live run touched: {:?}", live_run.status),
            )?;
            let p = store::get_proposal(&fx.registry, &ctx, proposal.id)
                .await
                .unwrap();
            ensure(
                p.status == ProposalStatus::Stale,
                format!("proposal: {p:?}"),
            )
        }),
        // ── Rolling summary: >40-message conversation folds oldest turns ─
        case!("rolling_summary_after_threshold", |fx| {
            let ctx = fx.ctx(RW);
            let convo = store::create_conversation(&fx.registry, &ctx, None)
                .await
                .unwrap();
            fx.exec(format!(
                "INSERT INTO \"{}\".ai_messages \
                 (id, conversation_id, role, content, context_refs, attachment_ids) \
                 SELECT uuid_generate_v4(), '{}', 'user', \
                        jsonb_build_object('type', 'text', 'text', 'history-' || g.i), \
                        '[]'::jsonb, '[]'::jsonb \
                 FROM generate_series(1, 45) AS g(i)",
                fx.schema, convo.id
            ))
            .await;
            // Turn 1 = the run's answer; turn 2 is consumed by the summary
            // fold after the run completes. Both report usage, and the fold's
            // tokens are metered on the run.
            let (engine, _m) = scripted_engine_with_usage(
                &fx,
                vec![
                    AssistantContent::text("fresh answer"),
                    AssistantContent::text("folded summary text"),
                ],
                vec![usage(40, 6), usage(300, 50)],
            )
            .await;
            let run = engine.start_run(&ctx, convo.id, req("next")).await.unwrap();
            let run = settle(&fx, &ctx, run.id).await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            let mut folded: Option<(Option<String>, Option<uuid::Uuid>)> = None;
            for _ in 0..400 {
                let c = store::get_conversation(&fx.registry, &ctx, convo.id)
                    .await
                    .unwrap();
                if c.summary.is_some() {
                    folded = Some((c.summary, c.summary_through_message_id));
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            let (summary, watermark) = folded.ok_or_else(|| "summary never folded".to_string())?;
            ensure(
                summary.as_deref() == Some("folded summary text"),
                format!("summary text wrong: {summary:?}"),
            )?;
            // Boundary: the watermark must be a folded (seeded, run_id NULL)
            // message — history wasn't skipped — and exactly the 20-message
            // verbatim tail must remain newer than it — nothing duplicated
            // or dropped at the fold edge.
            let wm = watermark.ok_or_else(|| "no fold watermark".to_string())?;
            ensure(
                fx.count_where("ai_messages", &format!("id = '{wm}' AND run_id IS NULL"))
                    .await
                    == 1,
                "watermark is not a folded message — skipped history".to_string(),
            )?;
            let newer = fx
                .count_where(
                    "ai_messages",
                    &format!(
                        "conversation_id = '{}' AND (created_at, id) > \
                         (SELECT created_at, id FROM \"{}\".ai_messages WHERE id = '{wm}')",
                        convo.id, fx.schema
                    ),
                )
                .await;
            ensure(
                newer == 20,
                format!("verbatim tail should be 20 msgs, is {newer}"),
            )?;
            // The fold records its usage before it commits the summary.
            let metered = store::get_run(&fx.registry, &ctx, run.id).await.unwrap();
            ensure(
                (
                    metered.tokens_used,
                    metered.prompt_tokens,
                    metered.completion_tokens,
                ) == (396, 340, 56),
                format!(
                    "fold tokens not metered on the run: total {}, prompt {}, completion {}",
                    metered.tokens_used, metered.prompt_tokens, metered.completion_tokens
                ),
            )
        }),
        // ── Run accounting (requirement 5.1) ───────────────────────────
        case!("run_records_effective_provider_and_model", |fx| {
            let (run, _e, _m, ctx) = drive(
                &fx,
                READS,
                read_then_text("c1", "list_accounts", json!({})),
                req("which accounts?"),
            )
            .await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            ensure(
                run.effective_provider_id.as_deref() == Some("override"),
                format!("effective provider {:?}", run.effective_provider_id),
            )?;
            ensure(
                run.effective_model_id.as_deref() == Some("openai:gpt-4o-mini"),
                format!("effective model {:?}", run.effective_model_id),
            )?;
            ensure(
                run.model_id.is_none() && run.provider_id.is_none(),
                format!(
                    "the selector was pinned: {:?}/{:?}",
                    run.provider_id, run.model_id
                ),
            )?;
            let msgs = store::list_messages(&fx.registry, &ctx, run.conversation_id, 50)
                .await
                .unwrap();
            let assistant: Vec<_> = msgs.iter().filter(|m| m.role == "assistant").collect();
            ensure(
                assistant.len() == 2,
                format!(
                    "expected a tool-call and a text message, got {}",
                    assistant.len()
                ),
            )?;
            ensure(
                assistant
                    .iter()
                    .all(|m| m.model_id.as_deref() == Some("openai:gpt-4o-mini")),
                format!(
                    "assistant messages carry {:?}",
                    assistant.iter().map(|m| &m.model_id).collect::<Vec<_>>()
                ),
            )
        }),
        // ── No-provider stop (requirement 5.3) ─────────────────────────
        case!("no_provider_fails_with_location", |fx| {
            use core_lib::copilot::lm;
            // Never set COPILOT_LM_PROVIDER for the process: other cases share
            // it. Property 17 covers the mapping when a provider is present.
            if lm::effective_lm_settings().is_ok() {
                eprintln!(
                    "  SKIP no_provider_fails_with_location: this process has a provider \
                     (COPILOT_LM_PROVIDER or platform settings)"
                );
                return Ok(());
            }
            if lm::no_provider_detail() != lm::NO_PROVIDER_DETAIL_SERVER {
                eprintln!(
                    "  SKIP no_provider_fails_with_location: this process runs as the local app"
                );
                return Ok(());
            }
            let ctx = fx.ctx(READS);
            let engine = RunnerEngine::new(Arc::clone(&fx.registry), None, Fanout::default());
            let convo = store::create_conversation(&fx.registry, &ctx, None)
                .await
                .unwrap();
            let run = engine
                .start_run(&ctx, convo.id, req("which accounts?"))
                .await
                .map_err(|e| format!("{e:?}"))?;
            let run = settle(&fx, &ctx, run.id).await;
            ensure(
                run.status == RunStatus::Failed,
                format!("run ended {:?}", run.status),
            )?;
            let error = run.error.clone().unwrap_or_default();
            ensure(
                error["code"] == "model_not_configured",
                format!("error {error}"),
            )?;
            let detail = error["message"].as_str().unwrap_or_default();
            ensure(
                detail == lm::NO_PROVIDER_DETAIL_SERVER && detail.contains("admin console"),
                format!("detail does not name the admin console: {detail:?}"),
            )?;
            ensure(
                run.effective_provider_id.as_deref() == Some(lm::PROVIDER_NONE),
                format!("effective provider {:?}", run.effective_provider_id),
            )?;
            ensure(
                run.effective_model_id.is_none(),
                format!("effective model {:?}", run.effective_model_id),
            )?;
            let failed = store::events_after(&fx.registry, &ctx, run.id, 0, 500)
                .await
                .unwrap()
                .into_iter()
                .find(|e| e.event_type == event::RUN_FAILED)
                .ok_or("no run.failed event")?;
            ensure(
                failed.data["message"] == lm::NO_PROVIDER_DETAIL_SERVER,
                format!("run.failed event carries {}", failed.data),
            )
        }),
        case!("usage_split_recorded", |fx| {
            let ctx = fx.ctx(READS);
            let (engine, _m) = scripted_engine_with_usage(
                &fx,
                read_then_text("c1", "list_accounts", json!({})),
                vec![usage(120, 15), usage(210, 30)],
            )
            .await;
            let convo = store::create_conversation(&fx.registry, &ctx, None)
                .await
                .unwrap();
            let run = engine
                .start_run(&ctx, convo.id, req("which accounts?"))
                .await
                .unwrap();
            let run = settle(&fx, &ctx, run.id).await;
            ensure(
                run.status == RunStatus::Completed,
                format!("{:?}", run.status),
            )?;
            ensure(
                (run.prompt_tokens, run.completion_tokens, run.tokens_used) == (330, 45, 375),
                format!(
                    "prompt {}, completion {}, total {}",
                    run.prompt_tokens, run.completion_tokens, run.tokens_used
                ),
            )
        }),
        case!("token_budget_exceeded_by_reported_usage", |fx| {
            let ctx = fx.ctx(READS);
            let (engine, _m) = scripted_engine_with_usage(
                &fx,
                read_then_text("c1", "list_accounts", json!({})),
                vec![usage(80, 40), usage(10, 10)],
            )
            .await;
            let convo = store::create_conversation(&fx.registry, &ctx, None)
                .await
                .unwrap();
            let run = engine
                .start_run(
                    &ctx,
                    convo.id,
                    StartRunRequest {
                        token_budget: Some(100),
                        ..req("which accounts?")
                    },
                )
                .await
                .unwrap();
            let run = settle(&fx, &ctx, run.id).await;
            ensure(run.status == RunStatus::Failed, format!("{:?}", run.status))?;
            ensure(
                run.error.as_ref().and_then(|e| e["code"].as_str()) == Some("budget_exceeded"),
                format!("error {:?}", run.error),
            )?;
            ensure(
                fx.count_where("ai_tool_calls", &format!("run_id = '{}'", run.id))
                    .await
                    == 0,
                "a tool ran after the budget was spent",
            )
        }),
        // ── LM-PAR-05 lane filter (HC06): an UNACTIVATED tenant (the
        // shared eval fixture is legacy-lane) sees zero sme.* tools in
        // every mode — the canonical-capability gate fails closed before
        // the model could ever call one. The activated-lane positive
        // coverage lives in `finance_copilot_model_tools.rs`.
        case!("sme_tools_absent_on_legacy_lane", |fx| {
            for mode in [
                core_lib::copilot::conversations::types::RunMode::Ask,
                core_lib::copilot::conversations::types::RunMode::Analyze,
                core_lib::copilot::conversations::types::RunMode::Act,
            ] {
                let specs =
                    core_lib::copilot::capabilities::tools_for(&fx.registry, mode, &fx.ctx(RW))
                        .await;
                ensure(
                    !specs.iter().any(|s| s.name.starts_with("sme.")),
                    format!("{mode:?} advertised sme tools on a legacy tenant"),
                )?;
            }
            Ok(())
        }),
        // ── Phase 2c-2: a trigger-origin run created through the store seam
        // is offered only read-only tools plus the one payables write the
        // document trigger may stage. No journal post, tax write, memory note
        // or receivables draft is ever advertised to it.
        case!(
            "trigger_run_advertises_reads_and_the_draft_bill_only",
            |fx| {
                let ctx = fx.ctx(&["ledger:read", "ledger:write"]);
                let automation = uuid::Uuid::new_v4();
                fx.exec(format!(
                    "INSERT INTO \"{}\".agent_automations (automation_id, tenant_id, entity_id, \
                 name, profile_id, worker_principal_id, schedule_kind, action_kind, max_runs, \
                 state, created_by_kind, created_by_id) \
                 VALUES ('{automation}', '{}', '{}', 'eval-trigger', 'agent.ap_specialist', '{}', \
                 'NONE', 'NONE', 100, 'ACTIVE', 'USER', 'owner')",
                    fx.schema,
                    fx.tenant,
                    uuid::Uuid::new_v4(),
                    uuid::Uuid::new_v4()
                ))
                .await;
                let (run, created) = store::create_trigger_run(
                &fx.registry,
                &ctx,
                store::NewTriggerRun {
                    automation_id: automation,
                    kind: core_lib::copilot::conversations::types::TriggerKind::DocumentRegistered,
                    entity_id: uuid::Uuid::new_v4(),
                    subject: json!({"evidence_version_id": uuid::Uuid::new_v4().to_string()}),
                    dedupe_key: "eval:trigger:document".to_string(),
                },
            )
            .await
            .map_err(|e| e.to_string())?;
                ensure(created, "trigger run not created")?;
                let (engine, model) =
                    scripted_engine(&fx, vec![AssistantContent::text("nothing to propose")]).await;
                engine.execute(&ctx, run.id).await;
                let done = store::get_run(&fx.registry, &ctx, run.id)
                    .await
                    .map_err(|e| e.to_string())?;
                ensure(
                    done.status == RunStatus::Completed,
                    format!("{:?}", done.status),
                )?;
                let request = model.last_request().ok_or("the model saw no request")?;
                let names: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
                ensure(
                    names.iter().any(|n| n == "ap.draft_bill"),
                    format!("the draft bill tool is not offered: {names:?}"),
                )?;
                let reads: Vec<&str> = core_lib::copilot::tools::tool_specs()
                    .into_iter()
                    .filter(|t| {
                        t.effect == core_lib::copilot::conversations::types::ToolEffect::ReadOnly
                    })
                    .map(|t| t.name)
                    .collect();
                for name in &names {
                    ensure(
                        name == "ap.draft_bill" || reads.contains(&name.as_str()),
                        format!("a trigger run was offered {name}: {names:?}"),
                    )?;
                }
                ensure(
                    !names.iter().any(|n| n == "submit_journal_entry"),
                    "submit_journal_entry was advertised to a trigger run".to_string(),
                )
            }
        ),
        // ── Phase 2c-6: a bank-import trigger run is an analyze run with no
        // profile: it is offered read-only tools and nothing else. No write, no
        // reach tool (not even the draft bill) and no journal post is
        // advertised, and its fixed instruction asks for proposals in words.
        case!("bank_import_trigger_run_advertises_reads_only", |fx| {
            let ctx = fx.ctx(&["ledger:read"]);
            let automation = uuid::Uuid::new_v4();
            fx.exec(format!(
                "INSERT INTO \"{}\".agent_automations (automation_id, tenant_id, entity_id, \
                 name, profile_id, worker_principal_id, schedule_kind, action_kind, max_runs, \
                 state, created_by_kind, created_by_id) \
                 VALUES ('{automation}', '{}', '{}', 'eval-trigger-bank', \
                 'agent.controller_reviewer', '{}', 'NONE', 'NONE', 100, 'ACTIVE', 'USER', 'owner')",
                fx.schema,
                fx.tenant,
                uuid::Uuid::new_v4(),
                uuid::Uuid::new_v4()
            ))
            .await;
            let (run, created) = store::create_trigger_run(
                &fx.registry,
                &ctx,
                store::NewTriggerRun {
                    automation_id: automation,
                    kind: core_lib::copilot::conversations::types::TriggerKind::BankImportCommitted,
                    entity_id: uuid::Uuid::new_v4(),
                    subject: json!({"import_id": uuid::Uuid::new_v4().to_string()}),
                    dedupe_key: "eval:trigger:bank".to_string(),
                },
            )
            .await
            .map_err(|e| e.to_string())?;
            ensure(created, "trigger run not created")?;
            ensure(
                run.profile.is_none()
                    && run.mode == core_lib::copilot::conversations::types::RunMode::Analyze,
                format!("{:?} {:?}", run.profile, run.mode),
            )?;
            let (engine, model) = scripted_engine(
                &fx,
                vec![AssistantContent::text("No line matches an open item.")],
            )
            .await;
            engine.execute(&ctx, run.id).await;
            let done = store::get_run(&fx.registry, &ctx, run.id)
                .await
                .map_err(|e| e.to_string())?;
            ensure(
                done.status == RunStatus::Completed,
                format!("{:?}", done.status),
            )?;
            let request = model.last_request().ok_or("the model saw no request")?;
            let names: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
            let reads: Vec<&str> = core_lib::copilot::tools::tool_specs()
                .into_iter()
                .filter(|t| {
                    t.effect == core_lib::copilot::conversations::types::ToolEffect::ReadOnly
                })
                .map(|t| t.name)
                .collect();
            for name in &names {
                ensure(
                    reads.contains(&name.as_str()),
                    format!("a bank trigger run was offered {name}: {names:?}"),
                )?;
            }
            let history = format!("{:?}", request.chat_history);
            ensure(
                history.contains("Propose no write"),
                format!("the instruction did not reach the model: {history}"),
            )
        }),
        // ── Phase 2c-7: a daily-sweep run is an analyze run with no profile: it
        // is offered read-only tools and nothing else, its instruction names the
        // two aging reads and the briefing date the platform pinned, and it asks
        // for no write.
        case!(
            "daily_sweep_trigger_run_advertises_reads_only_and_names_the_date",
            |fx| {
                let ctx = fx.ctx(&["ledger:read"]);
                let automation = uuid::Uuid::new_v4();
                fx.exec(format!(
                "INSERT INTO \"{}\".agent_automations (automation_id, tenant_id, entity_id, \
                 name, profile_id, worker_principal_id, schedule_kind, action_kind, max_runs, \
                 state, created_by_kind, created_by_id) \
                 VALUES ('{automation}', '{}', '{}', 'eval-trigger-daily', \
                 'agent.controller_reviewer', '{}', 'NONE', 'NONE', 100, 'ACTIVE', 'USER', 'owner')",
                fx.schema,
                fx.tenant,
                uuid::Uuid::new_v4(),
                uuid::Uuid::new_v4()
            ))
            .await;
                let (run, created) = store::create_trigger_run(
                    &fx.registry,
                    &ctx,
                    store::NewTriggerRun {
                        automation_id: automation,
                        kind: core_lib::copilot::conversations::types::TriggerKind::DailySweep,
                        entity_id: uuid::Uuid::new_v4(),
                        subject: json!({"date": "2026-11-19"}),
                        dedupe_key: "eval:trigger:daily".to_string(),
                    },
                )
                .await
                .map_err(|e| e.to_string())?;
                ensure(created, "trigger run not created")?;
                ensure(
                    run.profile.is_none()
                        && run.mode == core_lib::copilot::conversations::types::RunMode::Analyze,
                    format!("{:?} {:?}", run.profile, run.mode),
                )?;
                let (engine, model) = scripted_engine(
                    &fx,
                    vec![AssistantContent::text("Nothing needs a person today.")],
                )
                .await;
                engine.execute(&ctx, run.id).await;
                let done = store::get_run(&fx.registry, &ctx, run.id)
                    .await
                    .map_err(|e| e.to_string())?;
                ensure(
                    done.status == RunStatus::Completed,
                    format!("{:?}", done.status),
                )?;
                let request = model.last_request().ok_or("the model saw no request")?;
                let names: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
                let reads: Vec<&str> = core_lib::copilot::tools::tool_specs()
                    .into_iter()
                    .filter(|t| {
                        t.effect == core_lib::copilot::conversations::types::ToolEffect::ReadOnly
                    })
                    .map(|t| t.name)
                    .collect();
                for name in &names {
                    ensure(
                        reads.contains(&name.as_str()),
                        format!("a daily run was offered {name}: {names:?}"),
                    )?;
                }
                let history = format!("{:?}", request.chat_history);
                ensure(
                    history.contains("sme.ar_aging")
                        && history.contains("sme.ap_aging")
                        && history.contains("The briefing date is 2026-11-19."),
                    format!("the instruction or its date did not reach the model: {history}"),
                )
            }
        ),
        // ── Phase 2c-5: a document trigger run whose pinned document cannot be
        // read (here: no canonical lane to read it through) is not shown any
        // document. The model gets only the fixed refusal, which tells it to
        // write nothing, and none of the document's data block exists.
        case!(
            "document_trigger_run_without_a_readable_document_is_told_to_write_nothing",
            |fx| {
                let ctx = fx.ctx(&["ledger:read", "ledger:write"]);
                let automation = uuid::Uuid::new_v4();
                fx.exec(format!(
                    "INSERT INTO \"{}\".agent_automations (automation_id, tenant_id, entity_id, \
                 name, profile_id, worker_principal_id, schedule_kind, action_kind, max_runs, \
                 state, created_by_kind, created_by_id) \
                 VALUES ('{automation}', '{}', '{}', 'eval-trigger-doc', 'agent.ap_specialist', '{}', \
                 'NONE', 'NONE', 100, 'ACTIVE', 'USER', 'owner')",
                    fx.schema,
                    fx.tenant,
                    uuid::Uuid::new_v4(),
                    uuid::Uuid::new_v4()
                ))
                .await;
                let (run, created) = store::create_trigger_run(
                    &fx.registry,
                    &ctx,
                    store::NewTriggerRun {
                        automation_id: automation,
                        kind: core_lib::copilot::conversations::types::TriggerKind::DocumentRegistered,
                        entity_id: uuid::Uuid::new_v4(),
                        subject: json!({
                            "evidence_id": uuid::Uuid::new_v4().to_string(),
                            "evidence_version_id": uuid::Uuid::new_v4().to_string(),
                            "extraction_run_id": uuid::Uuid::new_v4().to_string(),
                        }),
                        dedupe_key: "eval:trigger:document:unreadable".to_string(),
                    },
                )
                .await
                .map_err(|e| e.to_string())?;
                ensure(created, "trigger run not created")?;
                let (engine, model) = scripted_engine(
                    &fx,
                    vec![AssistantContent::text("The document could not be read.")],
                )
                .await;
                engine.execute(&ctx, run.id).await;
                let done = store::get_run(&fx.registry, &ctx, run.id)
                    .await
                    .map_err(|e| e.to_string())?;
                ensure(
                    done.status == RunStatus::Completed,
                    format!("{:?}", done.status),
                )?;
                let request = model.last_request().ok_or("the model saw no request")?;
                let history = format!("{:?}", request.chat_history);
                ensure(
                    history.contains("could not be shown")
                        && history.contains("Do not propose any write"),
                    format!("the refusal did not reach the model: {history}"),
                )?;
                ensure(
                    !history.contains("<uploaded_document"),
                    format!("a document block reached the model: {history}"),
                )?;
                ensure(
                    !request
                        .preamble
                        .unwrap_or_default()
                        .contains("could not be shown"),
                    "the refusal got system weight".to_string(),
                )
            }
        ),
        case!("tax_profile_tools_absent_on_legacy_lane", |fx| {
            let specs = core_lib::copilot::capabilities::tools_for(
                &fx.registry,
                core_lib::copilot::conversations::types::RunMode::Analyze,
                &fx.ctx(RW),
            )
            .await;
            ensure(
                !specs
                    .iter()
                    .any(|s| core_lib::tax::profile::copilot::is_tool(s.name)),
                "legacy tenant advertised canonical tax profile tools".to_string(),
            )
        }),
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn copilot_eval_matrix() {
    let (_container, base_url, host, port_raw) = start_postgres().await;
    let port: u16 = port_raw.parse().unwrap();
    create_database(&base_url, "cpe_global_catalog").await;
    create_database(&base_url, "cpe_tenant_pool").await;
    let settings = settings_for(&host, port, "cpe_global_catalog", "cpe_tenant_pool");
    let registry = Arc::new(
        core_lib::db::DbRegistry::from_settings(&settings)
            .await
            .expect("registry"),
    );
    assert!(
        core_lib::db::bootstrap(&registry)
            .await
            .expect("bootstrap")
            .success
    );
    let tenant = uuid::Uuid::new_v4();
    ConnectionTrait::execute_unprepared(
        &registry.catalog,
        &format!(
            "INSERT INTO global_catalog.tenants (id, name, tier, target_schema_name) \
             VALUES ('{tenant}', 'Eval Tenant', 'STARTUP_POOL', 'cpe_tenant')"
        ),
    )
    .await
    .unwrap();
    assert!(
        core_lib::db::provision_startup_pool_tenant(&registry, tenant, "cpe_tenant")
            .await
            .unwrap()
            .success
    );
    let fx = Fx {
        registry,
        tenant,
        schema: "cpe_tenant".to_string(),
    };

    // Seed the accounts the write/read cases reference (shared fixture —
    // case writes use disjoint tax codes so no cross-case interference).
    let seed_ctx = fx.ctx(RW);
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
        AccountSpec {
            account_number: "2200".to_string(),
            account_name: "Tax Payable".to_string(),
            account_type: "LIABILITY".to_string(),
            is_active: None,
        },
    ] {
        accounting::insert_chart_account_scoped(&fx.registry, &seed_ctx, &spec)
            .await
            .unwrap();
    }

    let all = cases();
    let total = all.len();
    let mut failures: Vec<String> = Vec::new();
    for (name, run) in all {
        let fx = fx.clone();
        let result = tokio::spawn(async move { run(fx).await }).await;
        match result {
            Ok(Ok(())) => eprintln!("  PASS {name}"),
            Ok(Err(e)) => {
                eprintln!("  FAIL {name}: {e}");
                failures.push(format!("{name}: {e}"));
            }
            Err(join) => {
                eprintln!("  PANIC {name}: {join}");
                failures.push(format!("{name}: panic {join}"));
            }
        }
    }
    eprintln!(
        "\ncopilot eval matrix: {}/{} cases passed",
        total - failures.len(),
        total
    );
    assert!(
        failures.is_empty(),
        "{} eval cases failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
