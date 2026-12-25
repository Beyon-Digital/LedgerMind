//! Shared fixture drivers for the HC06 `finance_copilot_*` container
//! tests — included via `#[path]` by each test binary. Wraps the A02
//! `finance_agent_sme_support` fixture (real catalog + tenant schema,
//! real domain rows) with the copilot-facing helpers the lane needs:
//! tenant-context builders keyed to resolved principals, catalog
//! membership seeding for gated principals, the activation flip, and the
//! scripted-provider run engine.

#![allow(dead_code)]

mod common;
mod finance_harness;

#[allow(clippy::duplicate_mod)]
#[path = "finance_agent_sme_support.rs"]
pub mod sme_support;

use core_lib::auth::TenantContext;
use core_lib::copilot::conversations::fanout::Fanout;
use core_lib::copilot::conversations::runner::{RunnerEngine, StartRunRequest};
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::{Run, RunStatus};
use rig::completion::AssistantContent;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::Value;
use sme_support::Fx;
use std::sync::Arc;
use uuid::Uuid;

/// The owner principal's TenantContext — the run store keys conversations
/// on `ctx.user_id`, so this must be the real catalog user's id.
pub fn owner_tctx(fx: &Fx, scopes: &[&str]) -> TenantContext {
    TenantContext {
        user_id: fx.owner_ctx.principal().id().to_string(),
        tenant_id: fx.tenant.tenant_id.to_string(),
        schema_name: fx.tenant.schema.clone(),
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
    }
}

/// Full perimeter scopes for the owner principal — ledger R/W plus the
/// copilot/tool scopes every surface may legitimately hold.
pub const OWNER_SCOPES: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "copilot:write",
    "tax:read",
    "tax:write",
    "media:read",
    "media:write",
    "invoice:approve",
];

/// A catalog user + ACTIVE `entity_memberships` row at a chosen
/// role/scope set — the same two anchors `map_existing_tenant`
/// materializes for tenant users.
pub async fn member_user(fx: &Fx, role: &str, scopes: &[&str]) -> Uuid {
    let user = Uuid::new_v4();
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@hc06.test','!external-auth','','')"
        ))
        .await
        .unwrap();
    let scope_list = scopes
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.entity_memberships \
             (entity_id,user_id,role,granted_scopes) \
             VALUES ('{}','{user}','{role}',ARRAY[{scope_list}]::text[])",
            fx.entity_id
        ))
        .await
        .unwrap();
    user
}

/// Catalog user WITHOUT an entity membership — resolves nothing on the
/// canonical lane.
pub async fn stranger_user(fx: &Fx) -> Uuid {
    let user = Uuid::new_v4();
    fx.harness
        .registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@hc06.test','!external-auth','','')"
        ))
        .await
        .unwrap();
    user
}

pub fn member_tctx(fx: &Fx, user: Uuid, scopes: &[&str]) -> TenantContext {
    TenantContext {
        user_id: user.to_string(),
        tenant_id: fx.tenant.tenant_id.to_string(),
        schema_name: fx.tenant.schema.clone(),
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
    }
}

/// Flip the seeded profile row onto the canonical lane — the same
/// activation bit the posting tests use.
pub async fn activate(fx: &Fx) {
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&format!(
            "UPDATE {} SET migration_state = 'ACTIVE'",
            fx.tenant.table("legal_entity_profile")
        ))
        .await
        .expect("activate");
}

pub async fn exec_sql(fx: &Fx, sql: String) {
    fx.harness
        .pool_conn()
        .await
        .execute_unprepared(&sql)
        .await
        .unwrap();
}

pub async fn query_value(fx: &Fx, sql: String) -> Option<String> {
    fx.harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(DbBackend::Postgres, sql))
        .await
        .expect("query")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

pub async fn count_where(fx: &Fx, table: &str, cond: &str) -> i64 {
    let conn = fx.harness.pool_conn().await;
    let row = conn
        .query_one(Statement::from_string(
            DbBackend::Postgres,
            format!(
                "SELECT count(*)::text AS n FROM {} WHERE {cond}",
                fx.tenant.table(table)
            ),
        ))
        .await
        .unwrap()
        .expect("count row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

/// A run engine whose provider is fully scripted — every completion comes
/// from `TestCompletionModel`, no network, no stubbed dispatcher.
pub async fn scripted_engine(fx: &Fx, responses: Vec<AssistantContent>) -> RunnerEngine {
    scripted_engine_probe(fx, responses).await.0
}

/// [`scripted_engine`] plus a handle on the scripted model, so a test can prove
/// the engine did (or never did) ask it for a completion: the handle shares the
/// model's request record.
pub async fn scripted_engine_probe(
    fx: &Fx,
    responses: Vec<AssistantContent>,
) -> (RunnerEngine, dsir::TestCompletionModel) {
    let model = dsir::TestCompletionModel::new(responses);
    let probe = model.clone();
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
        RunnerEngine::new(Arc::clone(&fx.harness.registry), None, Fanout::default()).with_lm(lm),
        probe,
    )
}

/// Whether each text reached the model, and only inside the answers of tools:
/// never as a rule, a request or the model's own words.
pub fn shown_only_as_data(model: &dsir::TestCompletionModel, texts: &[&str]) -> Result<(), String> {
    let request = model.last_request().ok_or("the model saw no request")?;
    let rules = request.preamble.unwrap_or_default();
    for text in texts {
        if rules.contains(text) {
            return Err(format!("the rules say {text}"));
        }
        let mut shown = false;
        for message in request.chat_history.iter() {
            let said = format!("{message:?}");
            if !said.contains(text) {
                continue;
            }
            if !said.contains("ToolResult") {
                return Err(format!("{text} was shown outside a tool's answer: {said}"));
            }
            shown = true;
        }
        if !shown {
            return Err(format!("{text} never reached the model"));
        }
    }
    Ok(())
}

pub fn req(mode: &str, message: &str) -> StartRunRequest {
    StartRunRequest {
        message: message.to_string(),
        mode: Some(mode.to_string()),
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

/// Start a conversation+run and drive it IN THE CALLER'S TASK to a
/// stable state via the engine's own `execute` — the same entry point
/// the resume/recovery path uses.
pub async fn drive(
    fx: &Fx,
    ctx: &TenantContext,
    script: Vec<AssistantContent>,
    request: StartRunRequest,
) -> (RunnerEngine, Run) {
    let engine = scripted_engine(fx, script).await;
    let convo = store::create_conversation(&fx.harness.registry, ctx, None)
        .await
        .unwrap();
    // `start_run` spawns the engine's own `execute` — callers settle; do
    // NOT call `engine.execute` here or two executors race one run.
    let run = engine.start_run(ctx, convo.id, request).await.unwrap();
    (engine, run)
}

pub async fn run_events(fx: &Fx, ctx: &TenantContext, run_id: Uuid) -> Vec<String> {
    store::events_after(&fx.harness.registry, ctx, run_id, 0, 500)
        .await
        .unwrap()
        .iter()
        .map(|e| e.event_type.clone())
        .collect()
}

/// The result JSON of one durable `ai_tool_calls` row, when it exists.
pub async fn tool_call_result(fx: &Fx, run_id: Uuid, name: &str) -> Option<Value> {
    let conn = fx.harness.pool_conn().await;
    conn.query_one(Statement::from_string(
        DbBackend::Postgres,
        format!(
            "SELECT result::text AS result FROM {} WHERE run_id = '{run_id}' AND name = '{name}'",
            fx.tenant.table("ai_tool_calls"),
        ),
    ))
    .await
    .unwrap()
    .and_then(|r| {
        r.try_get::<Option<String>>("", "result")
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
    })
}

/// A balanced two-line journal payload — the `accounting::journal_payload`
/// wire shape (`debit`/`credit` Monetary_Strings, exact decimals only).
pub fn journal_payload(debit_account: &str, credit_account: &str, amount: &str) -> Value {
    serde_json::json!({
        "description": "copilot gate journal",
        "value_date": "2026-06-15",
        "lines": [
            {"account_number": debit_account, "debit": amount, "credit": "0.0000"},
            {"account_number": credit_account, "debit": "0.0000", "credit": amount}
        ]
    })
}

/// Poll until `run` reaches a terminal/parked state (bounded — a
/// settle-spinning run is a bug, not a slow test).
pub async fn settle(fx: &Fx, ctx: &TenantContext, run_id: Uuid) -> Run {
    for _ in 0..400 {
        let run = store::get_run(&fx.harness.registry, ctx, run_id)
            .await
            .unwrap();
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
