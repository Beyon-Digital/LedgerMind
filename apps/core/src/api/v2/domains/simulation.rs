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

async fn c_simulation_scenario_apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "simulation.scenario.apply", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_simulation_types_applyspec(c)?;
            Ok(crate::finance::simulation::service::apply_scenario(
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

async fn c_simulation_scenario_open(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "simulation.scenario.open", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_openspec(c)?;
            Ok(crate::finance::simulation::service::open_scenario(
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

async fn c_simulation_scenario_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "simulation.scenario.post", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_simulation_types_postspec(c)?;
            Ok(crate::finance::simulation::service::post_journal(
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

async fn c_simulation_scenario_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "simulation.scenario.run", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_runspec(c)?;
            Ok(crate::finance::simulation::service::run_scenario(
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

async fn r_simulation_get_scenario(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let scenario_id_v = r.q_uuid_req("scenario_id")?;
            Ok(
                crate::finance::simulation::service::get_scenario(r.registry, r.ctx, scenario_id_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_simulation_list_scenarios(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let limit_v = r.q_i64("limit")?;
            Ok(
                crate::finance::simulation::service::list_scenarios(r.registry, r.ctx, limit_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_simulation_list_batches(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let scenario_id_v = r.q_uuid_req("scenario_id")?;
            Ok(
                crate::finance::simulation::service::list_batches(r.registry, r.ctx, scenario_id_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_simulation_list_runs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let scenario_id_v = r.q_uuid_req("scenario_id")?;
            let limit_v = r.q_i64("limit")?;
            Ok(crate::finance::simulation::service::list_runs(
                r.registry,
                r.ctx,
                scenario_id_v,
                limit_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_simulation_get_diff_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let scenario_id_v = r.q_uuid_req("scenario_id")?;
            let run_id_v = r.q_uuid_req("run_id")?;
            Ok(crate::finance::simulation::service::get_diff_report(
                r.registry,
                r.ctx,
                scenario_id_v,
                run_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_simulation_list_proposals(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let scenario_id_v = r.q_uuid_req("scenario_id")?;
            let limit_v = r.q_i64("limit")?;
            Ok(crate::finance::simulation::service::list_proposals(
                r.registry,
                r.ctx,
                scenario_id_v,
                limit_v,
            )
            .await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/simulation.scenario.apply",
            post(c_simulation_scenario_apply),
        )
        .route(
            "/api/v2/finance/commands/simulation.scenario.open",
            post(c_simulation_scenario_open),
        )
        .route(
            "/api/v2/finance/commands/simulation.scenario.post",
            post(c_simulation_scenario_post),
        )
        .route(
            "/api/v2/finance/commands/simulation.scenario.run",
            post(c_simulation_scenario_run),
        )
        .route(
            "/api/v2/finance/reads/simulation/get_scenario",
            get(r_simulation_get_scenario),
        )
        .route(
            "/api/v2/finance/reads/simulation/list_scenarios",
            get(r_simulation_list_scenarios),
        )
        .route(
            "/api/v2/finance/reads/simulation/list_batches",
            get(r_simulation_list_batches),
        )
        .route(
            "/api/v2/finance/reads/simulation/list_runs",
            get(r_simulation_list_runs),
        )
        .route(
            "/api/v2/finance/reads/simulation/get_diff_report",
            get(r_simulation_get_diff_report),
        )
        .route(
            "/api/v2/finance/reads/simulation/list_proposals",
            get(r_simulation_list_proposals),
        )
}
