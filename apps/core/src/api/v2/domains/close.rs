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

async fn c_close_definition_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.definition.activate", |c| {
        Box::pin(async move {
            let definition_id_v = c.uuid("definition_id")?;
            let to_v: crate::finance::close::types::DefinitionStatus = c.parse_enum("to")?;
            let expected_version_v = c.i64("expected_version")?;
            Ok(crate::finance::close::service::definition_transition(
                c.registry,
                c.ctx,
                c.key(),
                definition_id_v,
                to_v,
                expected_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_close_definition_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.definition.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_definitioncreatespec(c)?;
            Ok(crate::finance::close::service::definition_create(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_close_definition_retire(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.definition.retire", |c| {
        Box::pin(async move {
            let definition_id_v = c.uuid("definition_id")?;
            let to_v: crate::finance::close::types::DefinitionStatus = c.parse_enum("to")?;
            let expected_version_v = c.i64("expected_version")?;
            Ok(crate::finance::close::service::definition_transition(
                c.registry,
                c.ctx,
                c.key(),
                definition_id_v,
                to_v,
                expected_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_close_definition_revise(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.definition.revise", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_definitionrevisespec(c)?;
            Ok(crate::finance::close::service::definition_revise(
                c.registry,
                c.ctx,
                c.key(),
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_close_evidence_attach(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.evidence.attach", |c| {
        Box::pin(async move {
            let run_id_v = c.uuid("run_id")?;
            let evidence_id_v = c.uuid("evidence_id")?;
            let check_key_v = c.opt_string("check_key")?;
            Ok(crate::finance::close::service::evidence_attach(
                c.registry,
                c.ctx,
                c.key(),
                run_id_v,
                evidence_id_v,
                check_key_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_close_period_commit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.period.commit", |c| {
        Box::pin(async move {
            let run_id_v = c.uuid("run_id")?;
            let to_state_v = c.string("to_state")?;
            let expected_version_v = c.i64("expected_version")?;
            let waiver_note_v = c.opt_string("waiver_note")?;
            Ok(crate::finance::close::service::period_commit(
                c.registry,
                c.ctx,
                c.key(),
                run_id_v,
                &to_state_v,
                expected_version_v,
                waiver_note_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_close_period_reopen(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.period.reopen", |c| {
        Box::pin(async move {
            let fiscal_period_id_v = c.uuid("fiscal_period_id")?;
            let reason_v = c.string("reason")?;
            let expected_version_v = c.i64("expected_version")?;
            let approval_id_v = c.uuid("approval_id")?;
            Ok(crate::finance::close::service::period_reopen(
                c.registry,
                c.ctx,
                c.key(),
                fiscal_period_id_v,
                reason_v,
                expected_version_v,
                approval_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_close_readiness_evaluate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.readiness.evaluate", |c| {
        Box::pin(async move {
            let run_id_v = c.uuid("run_id")?;
            let expected_version_v = c.i64("expected_version")?;
            Ok(crate::finance::close::service::readiness_evaluate(
                c.registry,
                c.ctx,
                c.key(),
                run_id_v,
                expected_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_close_run_open(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.run.open", |c| {
        Box::pin(async move {
            let definition_id_v = c.uuid("definition_id")?;
            let fiscal_period_id_v = c.uuid("fiscal_period_id")?;
            Ok(crate::finance::close::service::run_open(
                c.registry,
                c.ctx,
                c.key(),
                definition_id_v,
                fiscal_period_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_close_signoff_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "close.signoff.record", |c| {
        Box::pin(async move {
            let run_id_v = c.uuid("run_id")?;
            let snapshot_id_v = c.uuid("snapshot_id")?;
            let role_v = c.string("role")?;
            let note_v = c.opt_string("note")?;
            Ok(crate::finance::close::service::signoff_record(
                c.registry,
                c.ctx,
                c.key(),
                run_id_v,
                snapshot_id_v,
                role_v,
                note_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_close_get_definition(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let definition_id_v = r.q_uuid_req("definition_id")?;
            let v = crate::finance::close::rows::get_definition(tx, &definition_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_close_get_definition_by_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id_v = r
                .q_uuid("book_id")?
                .or_else(|| r.ctx.book_id())
                .ok_or_else(|| ApiErr::invalid_field("book_id", "missing_required"))?;
            let code_v = r.q_string_req("code")?;
            let v = crate::finance::close::rows::get_definition_by_code(
                tx,
                &r.ctx.entity_id(),
                &book_id_v,
                &code_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_close_list_definitions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id_v = r
                .q_uuid("book_id")?
                .or_else(|| r.ctx.book_id())
                .ok_or_else(|| ApiErr::invalid_field("book_id", "missing_required"))?;
            let v =
                crate::finance::close::rows::list_definitions(tx, &r.ctx.entity_id(), &book_id_v)
                    .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_close_list_checks(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let definition_id_v = r.q_uuid_req("definition_id")?;
            let definition_version_v =
                i32::try_from(r.q_i64_req("definition_version")?).unwrap_or(0);
            let v = crate::finance::close::rows::list_checks(
                tx,
                &definition_id_v,
                definition_version_v,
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

async fn r_close_get_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v = crate::finance::close::rows::get_run(tx, &run_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_close_snapshots_for_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v = crate::finance::close::rows::snapshots_for_run(tx, &run_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_close_get_epoch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let book_id_v = r
                .q_uuid("book_id")?
                .or_else(|| r.ctx.book_id())
                .ok_or_else(|| ApiErr::invalid_field("book_id", "missing_required"))?;
            let period_id_v = r.q_uuid_req("period_id")?;
            let v = crate::finance::close::rows::get_epoch(tx, &book_id_v, &period_id_v).await?;
            Ok(serde_json::json!([
                RowJson::into_json(v.0),
                RowJson::into_json(v.1)
            ]))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/close.definition.activate",
            post(c_close_definition_activate),
        )
        .route(
            "/api/v2/finance/commands/close.definition.create",
            post(c_close_definition_create),
        )
        .route(
            "/api/v2/finance/commands/close.definition.retire",
            post(c_close_definition_retire),
        )
        .route(
            "/api/v2/finance/commands/close.definition.revise",
            post(c_close_definition_revise),
        )
        .route(
            "/api/v2/finance/commands/close.evidence.attach",
            post(c_close_evidence_attach),
        )
        .route(
            "/api/v2/finance/commands/close.period.commit",
            post(c_close_period_commit),
        )
        .route(
            "/api/v2/finance/commands/close.period.reopen",
            post(c_close_period_reopen),
        )
        .route(
            "/api/v2/finance/commands/close.readiness.evaluate",
            post(c_close_readiness_evaluate),
        )
        .route(
            "/api/v2/finance/commands/close.run.open",
            post(c_close_run_open),
        )
        .route(
            "/api/v2/finance/commands/close.signoff.record",
            post(c_close_signoff_record),
        )
        .route(
            "/api/v2/finance/reads/close/get_definition",
            get(r_close_get_definition),
        )
        .route(
            "/api/v2/finance/reads/close/get_definition_by_code",
            get(r_close_get_definition_by_code),
        )
        .route(
            "/api/v2/finance/reads/close/list_definitions",
            get(r_close_list_definitions),
        )
        .route(
            "/api/v2/finance/reads/close/list_checks",
            get(r_close_list_checks),
        )
        .route("/api/v2/finance/reads/close/get_run", get(r_close_get_run))
        .route(
            "/api/v2/finance/reads/close/snapshots_for_run",
            get(r_close_snapshots_for_run),
        )
        .route(
            "/api/v2/finance/reads/close/get_epoch",
            get(r_close_get_epoch),
        )
}
