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

async fn c_treasury_assumptions_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "treasury.assumptions.register", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_assumptionspec(c)?;
            Ok(crate::finance::treasury::service::register_assumption(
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

async fn c_treasury_assumptions_withdraw(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "treasury.assumptions.withdraw", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_withdrawspec(c)?;
            Ok(crate::finance::treasury::service::withdraw_assumption(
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

async fn c_treasury_cash_accounts_declare(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "treasury.cash_accounts.declare",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_cashaccountspec(c)?;
                Ok(crate::finance::treasury::service::declare_cash_account(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_treasury_forecast_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "treasury.forecast.run", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_forecastspec(c)?;
            Ok(
                crate::finance::treasury::service::run_forecast(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_treasury_scenario_evaluate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "treasury.scenario.evaluate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_scenariospec(c)?;
            Ok(crate::finance::treasury::service::evaluate_scenario(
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

async fn c_treasury_suggestions_apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "treasury.suggestions.apply", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_treasury_types_applyspec(c)?;
            Ok(crate::finance::treasury::service::apply_suggestion(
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

async fn c_treasury_suggestions_propose(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "treasury.suggestions.propose", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_suggestionspec(c)?;
            Ok(crate::finance::treasury::service::propose_suggestion(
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

async fn r_treasury_cash_positions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let book_id_v = r
                .q_uuid("book_id")?
                .or_else(|| r.ctx.book_id())
                .ok_or_else(|| ApiErr::invalid_field("book_id", "missing_required"))?;
            Ok(crate::finance::treasury::service::cash_positions(
                r.registry,
                r.ctx,
                r.ctx.entity_id(),
                book_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_treasury_get_forecast(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let forecast_run_id_v = r.q_uuid_req("forecast_run_id")?;
            Ok(crate::finance::treasury::service::get_forecast(
                r.registry,
                r.ctx,
                forecast_run_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_treasury_list_forecast_runs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            Ok(
                crate::finance::treasury::service::list_forecast_runs(r.registry, r.ctx, limit_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_treasury_list_scenario_evaluations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            Ok(
                crate::finance::treasury::service::list_scenario_evaluations(
                    r.registry, r.ctx, limit_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn r_treasury_list_suggestions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let status_v = r.q_string("status")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            Ok(crate::finance::treasury::service::list_suggestions(
                r.registry,
                r.ctx,
                status_v.as_deref(),
                limit_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_treasury_list_cash_accounts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            Ok(crate::finance::treasury::service::list_cash_accounts(r.registry, r.ctx).await?)
        })
    })
    .await
}

async fn r_treasury_list_assumptions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            Ok(crate::finance::treasury::service::list_assumptions(r.registry, r.ctx).await?)
        })
    })
    .await
}

async fn r_treasury_get_assumption(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let assumption_id_v = r.q_uuid_req("assumption_id")?;
            let v = crate::finance::treasury::rows::get_assumption(
                tx,
                r.ctx.entity_id(),
                assumption_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_treasury_get_forecast_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v =
                crate::finance::treasury::rows::get_forecast_run(tx, r.ctx.entity_id(), run_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_treasury_list_forecast_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v = crate::finance::treasury::rows::list_forecast_lines(tx, run_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/treasury.assumptions.register",
            post(c_treasury_assumptions_register),
        )
        .route(
            "/api/v2/finance/commands/treasury.assumptions.withdraw",
            post(c_treasury_assumptions_withdraw),
        )
        .route(
            "/api/v2/finance/commands/treasury.cash_accounts.declare",
            post(c_treasury_cash_accounts_declare),
        )
        .route(
            "/api/v2/finance/commands/treasury.forecast.run",
            post(c_treasury_forecast_run),
        )
        .route(
            "/api/v2/finance/commands/treasury.scenario.evaluate",
            post(c_treasury_scenario_evaluate),
        )
        .route(
            "/api/v2/finance/commands/treasury.suggestions.apply",
            post(c_treasury_suggestions_apply),
        )
        .route(
            "/api/v2/finance/commands/treasury.suggestions.propose",
            post(c_treasury_suggestions_propose),
        )
        .route(
            "/api/v2/finance/reads/treasury/cash_positions",
            get(r_treasury_cash_positions),
        )
        .route(
            "/api/v2/finance/reads/treasury/get_forecast",
            get(r_treasury_get_forecast),
        )
        .route(
            "/api/v2/finance/reads/treasury/list_forecast_runs",
            get(r_treasury_list_forecast_runs),
        )
        .route(
            "/api/v2/finance/reads/treasury/list_scenario_evaluations",
            get(r_treasury_list_scenario_evaluations),
        )
        .route(
            "/api/v2/finance/reads/treasury/list_suggestions",
            get(r_treasury_list_suggestions),
        )
        .route(
            "/api/v2/finance/reads/treasury/list_cash_accounts",
            get(r_treasury_list_cash_accounts),
        )
        .route(
            "/api/v2/finance/reads/treasury/list_assumptions",
            get(r_treasury_list_assumptions),
        )
        .route(
            "/api/v2/finance/reads/treasury/get_assumption",
            get(r_treasury_get_assumption),
        )
        .route(
            "/api/v2/finance/reads/treasury/get_forecast_run",
            get(r_treasury_get_forecast_run),
        )
        .route(
            "/api/v2/finance/reads/treasury/list_forecast_lines",
            get(r_treasury_list_forecast_lines),
        )
}
