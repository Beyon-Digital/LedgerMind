//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::rows::RowJson;
use crate::api::v2::wire::ApiErr;
use crate::api::v2::{specs, wire};
use crate::AppState;

async fn c_agent_automation_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.automation.activate", |c| {
        Box::pin(async move {
            let automation_id_v = c.uuid("automation_id")?;
            let expect_version_v = c.i64("expect_version")?;
            Ok(crate::finance::copilot::enterprise::activate_automation(
                c.registry,
                c.ctx,
                c.key(),
                automation_id_v,
                expect_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_agent_automation_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.automation.cancel", |c| {
        Box::pin(async move {
            let automation_id_v = c.uuid("automation_id")?;
            let expect_version_v = c.i64("expect_version")?;
            Ok(crate::finance::copilot::enterprise::cancel_automation(
                c.registry,
                c.ctx,
                c.key(),
                automation_id_v,
                expect_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_agent_automation_disable(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.automation.disable", |c| {
        Box::pin(async move {
            let automation_id_v = c.uuid("automation_id")?;
            let expect_version_v = c.i64("expect_version")?;
            Ok(crate::finance::copilot::enterprise::disable_automation(
                c.registry,
                c.ctx,
                c.key(),
                automation_id_v,
                expect_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_agent_automation_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.automation.import", |c| {
        Box::pin(async move {
            let definition_id_v = c.uuid("definition_id")?;
            let profile_id_v = c.string("profile_id")?;
            let worker_principal_id_v = c.uuid("worker_principal_id")?;
            let book_id_v = c.opt_uuid("book_id")?;
            Ok(
                crate::finance::copilot::enterprise::import_legacy_automation(
                    c.registry,
                    c.ctx,
                    c.key(),
                    definition_id_v,
                    &profile_id_v,
                    worker_principal_id_v,
                    book_id_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_agent_automation_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.automation.register", |c| {
        Box::pin(async move {
            let new_v = specs::decode_newautomation(c)?;
            Ok(crate::finance::copilot::enterprise::register_automation(
                c.registry,
                c.ctx,
                c.key(),
                &new_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_agent_automation_suspend(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.automation.suspend", |c| {
        Box::pin(async move {
            let automation_id_v = c.uuid("automation_id")?;
            let expect_version_v = c.i64("expect_version")?;
            Ok(crate::finance::copilot::enterprise::suspend_automation(
                c.registry,
                c.ctx,
                c.key(),
                automation_id_v,
                expect_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_agent_eval_dataset_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.eval.dataset.register", |c| {
        Box::pin(async move {
            let new_v = specs::decode_newevaldataset(c)?;
            Ok(crate::finance::copilot::enterprise::register_eval_dataset(
                c.registry,
                c.ctx,
                c.key(),
                &new_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_agent_eval_run_queue(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.eval.run.queue", |c| {
        Box::pin(async move {
            let new_v = specs::decode_newevalrun(c)?;
            Ok(crate::finance::copilot::enterprise::queue_eval_run(
                c.registry,
                c.ctx,
                c.key(),
                &new_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_agent_memory_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.memory.record", |c| {
        Box::pin(async move {
            let input_v = specs::decode_newmemorynote(c)?;
            Ok(crate::finance::copilot::grounding::memory::record_note(
                c.registry,
                c.ctx,
                c.key(),
                input_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_agent_memory_forget(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "agent.memory.forget", |c| {
        Box::pin(async move {
            let (evidence_id, expected_version) = specs::decode_memory_forget(c)?;
            Ok(crate::finance::copilot::grounding::memory::forget_note(
                c.registry,
                c.ctx,
                c.key(),
                evidence_id,
                expected_version,
            )
            .await?)
        })
    })
    .await
}

async fn r_copilot_get_automation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let automation_id_v = r.q_uuid_req("automation_id")?;
            let v = crate::finance::copilot::enterprise::get_automation(
                r.registry,
                r.ctx,
                automation_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_copilot_list_automations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let state_v: Option<crate::finance::copilot::enterprise::AutomationState> =
                r.q_enum("state")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::copilot::enterprise::list_automations(
                r.registry, r.ctx, state_v, limit_v,
            )
            .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_copilot_list_my_memory_notes(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let limit = usize::try_from(r.limit(wire::DEFAULT_PAGE_LIMIT)?).unwrap_or(50);
            // Only the caller's own private notes: Copilot's memory is theirs to
            // see and to forget. Service principals have none.
            let notes = crate::finance::copilot::grounding::memory::own_notes(tx, r.ctx, limit)
                .await
                .map_err(|e| {
                    wire::ApiErr::new(
                        e.code().to_string(),
                        e.reason().to_string(),
                        "try again".to_string(),
                    )
                })?;
            let items = notes
                .into_iter()
                .filter_map(|n| {
                    Some(serde_json::json!({
                        "evidence_id": n.evidence_id.to_string(),
                        "summary": n.summary?,
                        "origin": n.origin,
                        "saved_at": crate::render::format_utc_isoformat(n.received_at),
                        "row_version": n.row_version,
                    }))
                })
                .collect();
            Ok(wire::paged(items, None))
        })
    })
    .await
}

async fn r_copilot_get_eval_dataset(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let dataset_id_v = r.q_uuid_req("dataset_id")?;
            let v = crate::finance::copilot::enterprise::get_eval_dataset(
                r.registry,
                r.ctx,
                dataset_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_copilot_get_eval_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v = crate::finance::copilot::enterprise::get_eval_run(r.registry, r.ctx, run_id_v)
                .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_copilot_automation_jobs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let automation_id_v = r.q_uuid_req("automation_id")?;
            let v = crate::finance::copilot::enterprise::automation_jobs(
                r.registry,
                r.ctx,
                automation_id_v,
            )
            .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_copilot_preview_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let tool_v = r.q_string_req("tool")?;
            let payable_v = r.q_bool_req("payable")?;
            let args_v = r.q_json("args")?.unwrap_or(Value::Null);
            let v = crate::finance::copilot::sme::previews::preview_record(
                r.registry,
                r.ctx,
                Box::leak(tool_v.into_boxed_str()),
                payable_v,
                &args_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_copilot_preview_confirm_match(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let tool_v = r.q_string_req("tool")?;
            let args_v = r.q_json("args")?.unwrap_or(Value::Null);
            let v = crate::finance::copilot::sme::previews::preview_confirm_match(
                r.registry,
                r.ctx,
                Box::leak(tool_v.into_boxed_str()),
                &args_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_copilot_preview_correct_document(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let tool_v = r.q_string_req("tool")?;
            let args_v = r.q_json("args")?.unwrap_or(Value::Null);
            let v = crate::finance::copilot::sme::previews::preview_correct_document(
                r.registry,
                r.ctx,
                Box::leak(tool_v.into_boxed_str()),
                &args_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_copilot_statement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let tool_v = r.q_string_req("tool")?;
            let receivable_v = r.q_bool_req("receivable")?;
            let args_v = r.q_json("args")?.unwrap_or(Value::Null);
            let max_items_v = usize::try_from(r.q_i64_req("max_items")?).unwrap_or(0);
            let v = crate::finance::copilot::sme::reads::statement(
                r.registry,
                r.ctx,
                Box::leak(tool_v.into_boxed_str()),
                receivable_v,
                &args_v,
                max_items_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/agent.automation.activate",
            post(c_agent_automation_activate),
        )
        .route(
            "/api/v2/finance/commands/agent.automation.cancel",
            post(c_agent_automation_cancel),
        )
        .route(
            "/api/v2/finance/commands/agent.automation.disable",
            post(c_agent_automation_disable),
        )
        .route(
            "/api/v2/finance/commands/agent.automation.import",
            post(c_agent_automation_import),
        )
        .route(
            "/api/v2/finance/commands/agent.automation.register",
            post(c_agent_automation_register),
        )
        .route(
            "/api/v2/finance/commands/agent.automation.suspend",
            post(c_agent_automation_suspend),
        )
        .route(
            "/api/v2/finance/commands/agent.eval.dataset.register",
            post(c_agent_eval_dataset_register),
        )
        .route(
            "/api/v2/finance/commands/agent.eval.run.queue",
            post(c_agent_eval_run_queue),
        )
        .route(
            "/api/v2/finance/commands/agent.memory.record",
            post(c_agent_memory_record),
        )
        .route(
            "/api/v2/finance/commands/agent.memory.forget",
            post(c_agent_memory_forget),
        )
        .route(
            "/api/v2/finance/reads/copilot/get_automation",
            get(r_copilot_get_automation),
        )
        .route(
            "/api/v2/finance/reads/copilot/list_automations",
            get(r_copilot_list_automations),
        )
        .route(
            "/api/v2/finance/reads/copilot/list_my_memory_notes",
            get(r_copilot_list_my_memory_notes),
        )
        .route(
            "/api/v2/finance/reads/copilot/get_eval_dataset",
            get(r_copilot_get_eval_dataset),
        )
        .route(
            "/api/v2/finance/reads/copilot/get_eval_run",
            get(r_copilot_get_eval_run),
        )
        .route(
            "/api/v2/finance/reads/copilot/automation_jobs",
            get(r_copilot_automation_jobs),
        )
        .route(
            "/api/v2/finance/reads/copilot/preview_record",
            get(r_copilot_preview_record),
        )
        .route(
            "/api/v2/finance/reads/copilot/preview_confirm_match",
            get(r_copilot_preview_confirm_match),
        )
        .route(
            "/api/v2/finance/reads/copilot/preview_correct_document",
            get(r_copilot_preview_correct_document),
        )
        .route(
            "/api/v2/finance/reads/copilot/statement",
            get(r_copilot_statement),
        )
}
