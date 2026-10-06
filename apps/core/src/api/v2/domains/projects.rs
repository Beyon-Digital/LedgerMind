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

async fn c_projects_allocation_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.allocation.run", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_allocationrunspec(c)?;
            Ok(crate::finance::projects::service::run_allocation(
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

async fn c_projects_budget_close(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.budget.close", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_budgettransitionspec(c)?;
            Ok(
                crate::finance::projects::service::close_budget(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_projects_budget_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.budget.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_projects_types_budgetcreatespec(c)?;
            Ok(
                crate::finance::projects::service::create_budget(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_projects_commitment_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.commitment.cancel", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_commitmenttransitionspec(c)?;
            Ok(crate::finance::projects::service::cancel_commitment(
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

async fn c_projects_commitment_commit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.commitment.commit", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_commitmenttransitionspec(c)?;
            Ok(crate::finance::projects::service::commit_commitment(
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

async fn c_projects_commitment_consume(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.commitment.consume", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_commitmentconsumespec(c)?;
            Ok(crate::finance::projects::service::consume_commitment(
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

async fn c_projects_commitment_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.commitment.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_commitmentcreatespec(c)?;
            Ok(crate::finance::projects::service::create_commitment(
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

async fn c_projects_commitment_release(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.commitment.release", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_commitmentreleasespec(c)?;
            Ok(crate::finance::projects::service::release_commitment(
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

async fn c_projects_commitment_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.commitment.submit", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_commitmenttransitionspec(c)?;
            Ok(crate::finance::projects::service::submit_commitment(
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

async fn c_projects_cost_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.cost.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_costentrycreatespec(c)?;
            Ok(
                crate::finance::projects::service::create_cost(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_projects_cost_transition(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.cost.transition", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_costentrytransitionspec(c)?;
            Ok(crate::finance::projects::service::transition_cost(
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

async fn c_projects_cost_center_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.cost_center.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_costcentercreatespec(c)?;
            Ok(crate::finance::projects::service::create_cost_center(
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

async fn c_projects_driver_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.driver.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_drivercreatespec(c)?;
            Ok(
                crate::finance::projects::service::create_driver(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_projects_driver_retire(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.driver.retire", |c| {
        Box::pin(async move {
            let driver_id_v = c.uuid("driver_id")?;
            let expected_version_v = c.i64("expected_version")?;
            Ok(crate::finance::projects::service::retire_driver(
                c.registry,
                c.ctx,
                c.key(),
                driver_id_v,
                expected_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_projects_entry_mark_billed(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.entry.mark_billed", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_entrybillingspec(c)?;
            Ok(
                crate::finance::projects::service::mark_billed(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_projects_milestone_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.milestone.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_milestonecreatespec(c)?;
            Ok(crate::finance::projects::service::create_milestone(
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

async fn c_projects_milestone_transition(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.milestone.transition", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_milestonetransitionspec(c)?;
            Ok(crate::finance::projects::service::transition_milestone(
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

async fn c_projects_pnl(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.pnl", |c| {
        Box::pin(async move {
            let project_id_v = c.uuid("project_id")?;
            let as_of_v = c.date("as_of")?;
            Ok(crate::finance::projects::service::project_pnl(
                c.registry,
                c.ctx,
                c.key(),
                project_id_v,
                as_of_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_projects_pnl_worker(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.pnl.worker", |c| {
        Box::pin(async move {
            let project_id_v = c.uuid("project_id")?;
            Ok(crate::finance::projects::service::worker_breakdown(
                c.registry,
                c.ctx,
                c.key(),
                project_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_projects_project_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.project.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_projectcreatespec(c)?;
            Ok(crate::finance::projects::service::create_project(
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

async fn c_projects_project_transition(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.project.transition", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_projecttransitionspec(c)?;
            Ok(crate::finance::projects::service::transition_project(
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

async fn c_projects_rate_profile_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.rate_profile.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_rateprofilecreatespec(c)?;
            Ok(crate::finance::projects::service::create_rate_profile(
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

async fn c_projects_rate_profile_retire(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.rate_profile.retire", |c| {
        Box::pin(async move {
            let rate_profile_id_v = c.uuid("rate_profile_id")?;
            let expected_version_v = c.i64("expected_version")?;
            Ok(crate::finance::projects::service::retire_rate_profile(
                c.registry,
                c.ctx,
                c.key(),
                rate_profile_id_v,
                expected_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_projects_rate_version_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.rate_version.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_rateversioncreatespec(c)?;
            Ok(crate::finance::projects::service::create_rate_version(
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

async fn c_projects_rate_version_transition(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "projects.rate_version.transition",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_rateversiontransitionspec(c)?;
                Ok(crate::finance::projects::service::transition_rate_version(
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

async fn c_projects_recurring_add_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "projects.recurring.add_version",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_templateversionspec(c)?;
                Ok(crate::finance::projects::service::add_template_version(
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

async fn c_projects_recurring_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.recurring.cancel", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_templatecancelspec(c)?;
            Ok(crate::finance::projects::service::cancel_template(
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

async fn c_projects_recurring_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.recurring.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_templatecreatespec(c)?;
            Ok(crate::finance::projects::service::create_template(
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

async fn c_projects_recurring_generate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.recurring.generate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_occurrencegeneratespec(c)?;
            Ok(crate::finance::projects::service::generate_occurrence_cmd(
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

async fn c_projects_recurring_renew(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.recurring.renew", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_templaterenewspec(c)?;
            Ok(crate::finance::projects::service::renew_template(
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

async fn c_projects_recurring_repair(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.recurring.repair", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_occurrencerepairspec(c)?;
            Ok(crate::finance::projects::service::repair_occurrence(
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

async fn c_projects_recurring_scan(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.recurring.scan", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_recurringscanspec(c)?;
            Ok(crate::finance::projects::service::scan_recurring(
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

async fn c_projects_recurring_transition(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.recurring.transition", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_templatetransitionspec(c)?;
            Ok(crate::finance::projects::service::transition_template(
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

async fn c_projects_recurring_usage(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.recurring.usage", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_usagerecordspec(c)?;
            Ok(
                crate::finance::projects::service::record_usage(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_projects_time_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.time.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_timeentrycreatespec(c)?;
            Ok(
                crate::finance::projects::service::create_time(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_projects_time_price(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.time.price", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_timeentrypricespec(c)?;
            Ok(
                crate::finance::projects::service::price_time(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_projects_time_transition(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.time.transition", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_timeentrytransitionspec(c)?;
            Ok(crate::finance::projects::service::transition_time(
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

async fn c_projects_wip_evaluate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.wip.evaluate", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_wipevaluatespec(c)?;
            Ok(
                crate::finance::projects::service::evaluate_wip(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_projects_wip_recognize(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.wip.recognize", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_wiprecognizespec(c)?;
            Ok(
                crate::finance::projects::service::recognize_wip(
                    c.registry,
                    c.ctx,
                    c.key(),
                    spec_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_projects_wip_recognize_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "projects.wip.recognize.request",
        |c| {
            Box::pin(async move {
                let evaluation_id_v = c.uuid("evaluation_id")?;
                Ok(crate::finance::projects::service::request_wip_recognition(
                    c.registry,
                    c.ctx,
                    c.key(),
                    evaluation_id_v,
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_projects_wip_policy_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.wip_policy.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_wippolicycreatespec(c)?;
            Ok(crate::finance::projects::service::create_wip_policy(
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

async fn c_projects_wip_policy_retire(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "projects.wip_policy.retire", |c| {
        Box::pin(async move {
            let policy_id_v = c.uuid("policy_id")?;
            let expected_version_v = c.i64("expected_version")?;
            Ok(crate::finance::projects::service::retire_wip_policy(
                c.registry,
                c.ctx,
                c.key(),
                policy_id_v,
                expected_version_v,
            )
            .await?)
        })
    })
    .await
}

async fn r_projects_get_cost_center(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let cost_center_id_v = r.q_uuid_req("cost_center_id")?;
            let v = crate::finance::projects::rows::get_cost_center(
                tx,
                &r.ctx.entity_id(),
                &cost_center_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_cost_center_by_code(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let code_v = r.q_string_req("code")?;
            let v = crate::finance::projects::rows::get_cost_center_by_code(
                tx,
                &r.ctx.entity_id(),
                &code_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_project(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let project_id_v = r.q_uuid_req("project_id")?;
            let v =
                crate::finance::projects::rows::get_project(tx, &r.ctx.entity_id(), &project_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_budget(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let budget_id_v = r.q_uuid_req("budget_id")?;
            let v =
                crate::finance::projects::rows::get_budget(tx, &r.ctx.entity_id(), &budget_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_budget_event_by_dedupe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let budget_id_v = r.q_uuid_req("budget_id")?;
            let dedupe_key_v = r.q_string_req("dedupe_key")?;
            let v = crate::finance::projects::rows::get_budget_event_by_dedupe(
                tx,
                &r.ctx.entity_id(),
                &budget_id_v,
                &dedupe_key_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_commitment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let commitment_id_v = r.q_uuid_req("commitment_id")?;
            let v = crate::finance::projects::rows::get_commitment(
                tx,
                &r.ctx.entity_id(),
                &commitment_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_time_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let time_entry_id_v = r.q_uuid_req("time_entry_id")?;
            let v = crate::finance::projects::rows::get_time_entry(
                tx,
                &r.ctx.entity_id(),
                &time_entry_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_cost_entry_by_dedupe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let project_id_v = r.q_uuid_req("project_id")?;
            let dedupe_key_v = r.q_string_req("dedupe_key")?;
            let v = crate::finance::projects::rows::get_cost_entry_by_dedupe(
                tx,
                &r.ctx.entity_id(),
                &project_id_v,
                &dedupe_key_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_cost_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let cost_entry_id_v = r.q_uuid_req("cost_entry_id")?;
            let v = crate::finance::projects::rows::get_cost_entry(
                tx,
                &r.ctx.entity_id(),
                &cost_entry_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_rate_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let rate_profile_id_v = r.q_uuid_req("rate_profile_id")?;
            let v = crate::finance::projects::rows::get_rate_profile(
                tx,
                &r.ctx.entity_id(),
                &rate_profile_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_rate_version(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let rate_version_id_v = r.q_uuid_req("rate_version_id")?;
            let v = crate::finance::projects::rows::get_rate_version(
                tx,
                &r.ctx.entity_id(),
                &rate_version_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_milestone(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let milestone_id_v = r.q_uuid_req("milestone_id")?;
            let v = crate::finance::projects::rows::get_milestone(
                tx,
                &r.ctx.entity_id(),
                &milestone_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_template(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let template_id_v = r.q_uuid_req("template_id")?;
            let v = crate::finance::projects::rows::get_template(
                tx,
                &r.ctx.entity_id(),
                &template_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_occurrence(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let occurrence_id_v = r.q_uuid_req("occurrence_id")?;
            let v = crate::finance::projects::rows::get_occurrence(
                tx,
                &r.ctx.entity_id(),
                &occurrence_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_occurrence_by_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let template_id_v = r.q_uuid_req("template_id")?;
            let occurrence_key_v = r.q_string_req("occurrence_key")?;
            let v = crate::finance::projects::rows::get_occurrence_by_key(
                tx,
                &r.ctx.entity_id(),
                &template_id_v,
                &occurrence_key_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_wip_policy(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let policy_id_v = r.q_uuid_req("policy_id")?;
            let v = crate::finance::projects::rows::get_wip_policy(
                tx,
                &r.ctx.entity_id(),
                &policy_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_wip_evaluation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let evaluation_id_v = r.q_uuid_req("evaluation_id")?;
            let v = crate::finance::projects::rows::get_wip_evaluation(
                tx,
                &r.ctx.entity_id(),
                &evaluation_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_wip_evaluation_at(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let project_id_v = r.q_uuid_req("project_id")?;
            let kind_v: crate::finance::projects::types::WipEvaluationKind =
                r.q_enum_req("kind")?;
            let as_of_v = r.q_date_req("as_of")?;
            let v = crate::finance::projects::rows::get_wip_evaluation_at(
                tx,
                &r.ctx.entity_id(),
                &project_id_v,
                kind_v,
                &as_of_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_driver(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let driver_id_v = r.q_uuid_req("driver_id")?;
            let v =
                crate::finance::projects::rows::get_driver(tx, &r.ctx.entity_id(), &driver_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_projects_get_allocation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let allocation_id_v = r.q_uuid_req("allocation_id")?;
            let v = crate::finance::projects::rows::get_allocation(
                tx,
                &r.ctx.entity_id(),
                &allocation_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/projects.allocation.run",
            post(c_projects_allocation_run),
        )
        .route(
            "/api/v2/finance/commands/projects.budget.close",
            post(c_projects_budget_close),
        )
        .route(
            "/api/v2/finance/commands/projects.budget.create",
            post(c_projects_budget_create),
        )
        .route(
            "/api/v2/finance/commands/projects.commitment.cancel",
            post(c_projects_commitment_cancel),
        )
        .route(
            "/api/v2/finance/commands/projects.commitment.commit",
            post(c_projects_commitment_commit),
        )
        .route(
            "/api/v2/finance/commands/projects.commitment.consume",
            post(c_projects_commitment_consume),
        )
        .route(
            "/api/v2/finance/commands/projects.commitment.create",
            post(c_projects_commitment_create),
        )
        .route(
            "/api/v2/finance/commands/projects.commitment.release",
            post(c_projects_commitment_release),
        )
        .route(
            "/api/v2/finance/commands/projects.commitment.submit",
            post(c_projects_commitment_submit),
        )
        .route(
            "/api/v2/finance/commands/projects.cost.create",
            post(c_projects_cost_create),
        )
        .route(
            "/api/v2/finance/commands/projects.cost.transition",
            post(c_projects_cost_transition),
        )
        .route(
            "/api/v2/finance/commands/projects.cost_center.create",
            post(c_projects_cost_center_create),
        )
        .route(
            "/api/v2/finance/commands/projects.driver.create",
            post(c_projects_driver_create),
        )
        .route(
            "/api/v2/finance/commands/projects.driver.retire",
            post(c_projects_driver_retire),
        )
        .route(
            "/api/v2/finance/commands/projects.entry.mark_billed",
            post(c_projects_entry_mark_billed),
        )
        .route(
            "/api/v2/finance/commands/projects.milestone.create",
            post(c_projects_milestone_create),
        )
        .route(
            "/api/v2/finance/commands/projects.milestone.transition",
            post(c_projects_milestone_transition),
        )
        .route(
            "/api/v2/finance/commands/projects.pnl",
            post(c_projects_pnl),
        )
        .route(
            "/api/v2/finance/commands/projects.pnl.worker",
            post(c_projects_pnl_worker),
        )
        .route(
            "/api/v2/finance/commands/projects.project.create",
            post(c_projects_project_create),
        )
        .route(
            "/api/v2/finance/commands/projects.project.transition",
            post(c_projects_project_transition),
        )
        .route(
            "/api/v2/finance/commands/projects.rate_profile.create",
            post(c_projects_rate_profile_create),
        )
        .route(
            "/api/v2/finance/commands/projects.rate_profile.retire",
            post(c_projects_rate_profile_retire),
        )
        .route(
            "/api/v2/finance/commands/projects.rate_version.create",
            post(c_projects_rate_version_create),
        )
        .route(
            "/api/v2/finance/commands/projects.rate_version.transition",
            post(c_projects_rate_version_transition),
        )
        .route(
            "/api/v2/finance/commands/projects.recurring.add_version",
            post(c_projects_recurring_add_version),
        )
        .route(
            "/api/v2/finance/commands/projects.recurring.cancel",
            post(c_projects_recurring_cancel),
        )
        .route(
            "/api/v2/finance/commands/projects.recurring.create",
            post(c_projects_recurring_create),
        )
        .route(
            "/api/v2/finance/commands/projects.recurring.generate",
            post(c_projects_recurring_generate),
        )
        .route(
            "/api/v2/finance/commands/projects.recurring.renew",
            post(c_projects_recurring_renew),
        )
        .route(
            "/api/v2/finance/commands/projects.recurring.repair",
            post(c_projects_recurring_repair),
        )
        .route(
            "/api/v2/finance/commands/projects.recurring.scan",
            post(c_projects_recurring_scan),
        )
        .route(
            "/api/v2/finance/commands/projects.recurring.transition",
            post(c_projects_recurring_transition),
        )
        .route(
            "/api/v2/finance/commands/projects.recurring.usage",
            post(c_projects_recurring_usage),
        )
        .route(
            "/api/v2/finance/commands/projects.time.create",
            post(c_projects_time_create),
        )
        .route(
            "/api/v2/finance/commands/projects.time.price",
            post(c_projects_time_price),
        )
        .route(
            "/api/v2/finance/commands/projects.time.transition",
            post(c_projects_time_transition),
        )
        .route(
            "/api/v2/finance/commands/projects.wip.evaluate",
            post(c_projects_wip_evaluate),
        )
        .route(
            "/api/v2/finance/commands/projects.wip.recognize",
            post(c_projects_wip_recognize),
        )
        .route(
            "/api/v2/finance/commands/projects.wip.recognize.request",
            post(c_projects_wip_recognize_request),
        )
        .route(
            "/api/v2/finance/commands/projects.wip_policy.create",
            post(c_projects_wip_policy_create),
        )
        .route(
            "/api/v2/finance/commands/projects.wip_policy.retire",
            post(c_projects_wip_policy_retire),
        )
        .route(
            "/api/v2/finance/reads/projects/get_cost_center",
            get(r_projects_get_cost_center),
        )
        .route(
            "/api/v2/finance/reads/projects/get_cost_center_by_code",
            get(r_projects_get_cost_center_by_code),
        )
        .route(
            "/api/v2/finance/reads/projects/get_project",
            get(r_projects_get_project),
        )
        .route(
            "/api/v2/finance/reads/projects/get_budget",
            get(r_projects_get_budget),
        )
        .route(
            "/api/v2/finance/reads/projects/get_budget_event_by_dedupe",
            get(r_projects_get_budget_event_by_dedupe),
        )
        .route(
            "/api/v2/finance/reads/projects/get_commitment",
            get(r_projects_get_commitment),
        )
        .route(
            "/api/v2/finance/reads/projects/get_time_entry",
            get(r_projects_get_time_entry),
        )
        .route(
            "/api/v2/finance/reads/projects/get_cost_entry_by_dedupe",
            get(r_projects_get_cost_entry_by_dedupe),
        )
        .route(
            "/api/v2/finance/reads/projects/get_cost_entry",
            get(r_projects_get_cost_entry),
        )
        .route(
            "/api/v2/finance/reads/projects/get_rate_profile",
            get(r_projects_get_rate_profile),
        )
        .route(
            "/api/v2/finance/reads/projects/get_rate_version",
            get(r_projects_get_rate_version),
        )
        .route(
            "/api/v2/finance/reads/projects/get_milestone",
            get(r_projects_get_milestone),
        )
        .route(
            "/api/v2/finance/reads/projects/get_template",
            get(r_projects_get_template),
        )
        .route(
            "/api/v2/finance/reads/projects/get_occurrence",
            get(r_projects_get_occurrence),
        )
        .route(
            "/api/v2/finance/reads/projects/get_occurrence_by_key",
            get(r_projects_get_occurrence_by_key),
        )
        .route(
            "/api/v2/finance/reads/projects/get_wip_policy",
            get(r_projects_get_wip_policy),
        )
        .route(
            "/api/v2/finance/reads/projects/get_wip_evaluation",
            get(r_projects_get_wip_evaluation),
        )
        .route(
            "/api/v2/finance/reads/projects/get_wip_evaluation_at",
            get(r_projects_get_wip_evaluation_at),
        )
        .route(
            "/api/v2/finance/reads/projects/get_driver",
            get(r_projects_get_driver),
        )
        .route(
            "/api/v2/finance/reads/projects/get_allocation",
            get(r_projects_get_allocation),
        )
}
