//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
//!
//! Three handlers are hand-wired after generation and must be kept when this file
//! is regenerated: `r_workflow_get_approval` and `r_workflow_list_approvals` pass
//! their rows through `api::v2::approval_words::annotate`, which adds `readable`
//! and `rule`; `c_workflow_approval_decide` calls `decide_approval_command`, which
//! refuses an APPROVE of a held AI approval (`ai_write_has_no_executor`).
//! `approval_words::tests` fails if any of the three calls is lost.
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

async fn c_workflow_approval_decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.approval.decide", |c| {
        Box::pin(async move {
            let approval_id_v = c.uuid("approval_id")?;
            let decision_v: crate::finance::workflow::types::ApprovalStepDecision =
                c.parse_enum("decision")?;
            let reason_v = c.opt_string("reason")?;
            Ok(crate::finance::workflow::service::decide_approval_command(
                c.registry,
                c.ctx,
                c.key(),
                approval_id_v,
                decision_v,
                reason_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_workflow_approval_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.approval.request", |c| {
        Box::pin(async move {
            let input_v = specs::decode_newapproval(c)?;
            Ok(
                crate::finance::workflow::service::request_approval_from_caller(
                    c.registry,
                    c.ctx,
                    c.key(),
                    input_v,
                )
                .await?,
            )
        })
    })
    .await
}

async fn c_workflow_approval_revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.approval.revoke", |c| {
        Box::pin(async move {
            let approval_id_v = c.uuid("approval_id")?;
            let reason_v = c.opt_string("reason")?;
            Ok(crate::finance::workflow::service::revoke_approval(
                c.registry,
                c.ctx,
                c.key(),
                approval_id_v,
                reason_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_workflow_approvals_expire_overdue(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "workflow.approvals.expire_overdue",
        |c| {
            Box::pin(async move {
                Ok(crate::finance::workflow::service::expire_overdue_approvals(
                    c.registry,
                    c.ctx,
                    c.key(),
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_workflow_dead_letter_resolve(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.dead_letter.resolve", |c| {
        Box::pin(async move {
            let dead_letter_id_v = c.uuid("dead_letter_id")?;
            let resolution_v = c.string("resolution")?;
            Ok(crate::finance::workflow::service::resolve_dead_letter(
                c.registry,
                c.ctx,
                c.key(),
                dead_letter_id_v,
                &resolution_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_workflow_execute(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.execute", |c| {
        Box::pin(async move {
            let input_v = specs::decode_executeinput(c)?;
            Ok(crate::finance::workflow::service::execute_bound(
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

async fn c_workflow_policy_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.policy.activate", |c| {
        Box::pin(async move {
            let name_v = c.string("name")?;
            let revision_v = c.i32("revision")?;
            Ok(crate::finance::workflow::service::activate_policy_set(
                c.registry,
                c.ctx,
                c.key(),
                &name_v,
                revision_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_workflow_policy_evaluate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.policy.evaluate", |c| {
        Box::pin(async move {
            let set_name_v = c.string("set_name")?;
            let input_v = specs::decode_workflow_types_policyinput(c)?;
            Ok(crate::finance::workflow::service::evaluate_policy(
                c.registry,
                c.ctx,
                c.key(),
                &set_name_v,
                input_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_workflow_policy_upsert_set(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.policy.upsert_set", |c| {
        Box::pin(async move {
            let input_v = specs::decode_newpolicyset(c)?;
            Ok(crate::finance::workflow::service::upsert_policy_set(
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

async fn c_workflow_preview_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.preview.create", |c| {
        Box::pin(async move {
            let input_v = specs::decode_newpreview(c)?;
            Ok(crate::finance::workflow::service::create_preview(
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

async fn c_workflow_previews_expire_overdue(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "workflow.previews.expire_overdue",
        |c| {
            Box::pin(async move {
                Ok(crate::finance::workflow::service::expire_overdue_previews(
                    c.registry,
                    c.ctx,
                    c.key(),
                )
                .await?)
            })
        },
    )
    .await
}

async fn c_workflow_workitem_claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.workitem.claim", |c| {
        Box::pin(async move {
            let work_item_id_v = c.uuid("work_item_id")?;
            let worker_v = c.string("worker")?;
            let lease_ms_v = c.i64("lease_ms")?;
            Ok(crate::finance::workflow::service::claim_work_item(
                c.registry,
                c.ctx,
                c.key(),
                work_item_id_v,
                &worker_v,
                lease_ms_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_workflow_workitem_claim_next(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.workitem.claim_next", |c| {
        Box::pin(async move {
            let queue_v = c.string("queue")?;
            let worker_v = c.string("worker")?;
            let lease_ms_v = c.i64("lease_ms")?;
            let limit_v = c.i64("limit")?;
            Ok(crate::finance::workflow::service::claim_next_work_item(
                c.registry,
                c.ctx,
                c.key(),
                &queue_v,
                &worker_v,
                lease_ms_v,
                limit_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_workflow_workitem_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.workitem.create", |c| {
        Box::pin(async move {
            let input_v = specs::decode_newworkitem(c)?;
            Ok(crate::finance::workflow::service::create_work_item(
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

async fn c_workflow_workitem_transition(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "workflow.workitem.transition", |c| {
        Box::pin(async move {
            let work_item_id_v = c.uuid("work_item_id")?;
            let spec_v = specs::decode_transitionspec(c)?;
            Ok(crate::finance::workflow::service::transition_work_item(
                c.registry,
                c.ctx,
                c.key(),
                work_item_id_v,
                spec_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_workflow_workitems_sync_dead_letters(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "workflow.workitems.sync_dead_letters",
        |c| {
            Box::pin(async move {
                let limit_v = c.i64("limit")?;
                Ok(
                    crate::finance::workflow::service::sync_dead_letter_work_items(
                        c.registry,
                        c.ctx,
                        c.key(),
                        limit_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn r_workflow_get_approval(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let approval_id_v = r.q_uuid_req("approval_id")?;
            let v =
                crate::finance::workflow::service::get_approval(r.registry, r.ctx, approval_id_v)
                    .await?;
            let annotated = match v {
                Some(row) => crate::api::v2::approval_words::annotate(r.registry, r.ctx, vec![row])
                    .await?
                    .into_iter()
                    .next(),
                None => None,
            };
            wire::found(annotated)
        })
    })
    .await
}

async fn r_workflow_list_approvals(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let state_v: Option<crate::finance::workflow::types::ApprovalState> =
                r.q_enum("state")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::workflow::service::list_approvals(
                r.registry, r.ctx, state_v, limit_v,
            )
            .await?;
            Ok(wire::paged(
                crate::api::v2::approval_words::annotate(r.registry, r.ctx, v).await?,
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_workflow_list_approval_steps(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let approval_id_v = r.q_uuid_req("approval_id")?;
            let v = crate::finance::workflow::service::list_approval_steps(
                r.registry,
                r.ctx,
                approval_id_v,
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

async fn r_workflow_get_work_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let work_item_id_v = r.q_uuid_req("work_item_id")?;
            let v =
                crate::finance::workflow::service::get_work_item(r.registry, r.ctx, work_item_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_workflow_list_work_items(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let queue_v = r.q_string("queue")?;
            let status_v: Option<crate::finance::workflow::types::WorkItemStatus> =
                r.q_enum("status")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::workflow::service::list_work_items(
                r.registry, r.ctx, queue_v, status_v, limit_v,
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

async fn r_workflow_get_preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let preview_id_v = r.q_uuid_req("preview_id")?;
            let v = crate::finance::workflow::service::get_preview(r.registry, r.ctx, preview_id_v)
                .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_workflow_list_previews(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let status_v: Option<crate::finance::workflow::types::PreviewStatus> =
                r.q_enum("status")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::workflow::service::list_previews(
                r.registry, r.ctx, status_v, limit_v,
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

async fn r_workflow_get_policy_set(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let name_v = r.q_string_req("name")?;
            let revision_v = i32::try_from(r.q_i64_req("revision")?).unwrap_or(0);
            let v = crate::finance::workflow::service::get_policy_set(
                r.registry, r.ctx, &name_v, revision_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_workflow_list_policy_decisions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::workflow::service::list_policy_decisions(
                r.registry, r.ctx, limit_v,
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

async fn r_workflow_list_policy_rules(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let policy_set_id_v = r.q_uuid_req("policy_set_id")?;
            let v = crate::finance::workflow::service::list_policy_rules(
                r.registry,
                r.ctx,
                policy_set_id_v,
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

async fn r_workflow_active_set(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let name_v = r.q_string_req("name")?;
            let v = crate::finance::workflow::policy::active_set(tx, r.ctx.entity_id(), &name_v)
                .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_workflow_get_set(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let name_v = r.q_string_req("name")?;
            let revision_v = i32::try_from(r.q_i64_req("revision")?).unwrap_or(0);
            let v = crate::finance::workflow::policy::get_set(
                tx,
                r.ctx.entity_id(),
                &name_v,
                revision_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_workflow_get_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let decision_id_v = r.q_uuid_req("decision_id")?;
            let v = crate::finance::workflow::policy::get_decision(tx, &decision_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_workflow_list_decisions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v =
                crate::finance::workflow::policy::list_decisions(tx, r.ctx.entity_id(), limit_v)
                    .await?;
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
            "/api/v2/finance/commands/workflow.approval.decide",
            post(c_workflow_approval_decide),
        )
        .route(
            "/api/v2/finance/commands/workflow.approval.request",
            post(c_workflow_approval_request),
        )
        .route(
            "/api/v2/finance/commands/workflow.approval.revoke",
            post(c_workflow_approval_revoke),
        )
        .route(
            "/api/v2/finance/commands/workflow.approvals.expire_overdue",
            post(c_workflow_approvals_expire_overdue),
        )
        .route(
            "/api/v2/finance/commands/workflow.dead_letter.resolve",
            post(c_workflow_dead_letter_resolve),
        )
        .route(
            "/api/v2/finance/commands/workflow.execute",
            post(c_workflow_execute),
        )
        .route(
            "/api/v2/finance/commands/workflow.policy.activate",
            post(c_workflow_policy_activate),
        )
        .route(
            "/api/v2/finance/commands/workflow.policy.evaluate",
            post(c_workflow_policy_evaluate),
        )
        .route(
            "/api/v2/finance/commands/workflow.policy.upsert_set",
            post(c_workflow_policy_upsert_set),
        )
        .route(
            "/api/v2/finance/commands/workflow.preview.create",
            post(c_workflow_preview_create),
        )
        .route(
            "/api/v2/finance/commands/workflow.previews.expire_overdue",
            post(c_workflow_previews_expire_overdue),
        )
        .route(
            "/api/v2/finance/commands/workflow.workitem.claim",
            post(c_workflow_workitem_claim),
        )
        .route(
            "/api/v2/finance/commands/workflow.workitem.claim_next",
            post(c_workflow_workitem_claim_next),
        )
        .route(
            "/api/v2/finance/commands/workflow.workitem.create",
            post(c_workflow_workitem_create),
        )
        .route(
            "/api/v2/finance/commands/workflow.workitem.transition",
            post(c_workflow_workitem_transition),
        )
        .route(
            "/api/v2/finance/commands/workflow.workitems.sync_dead_letters",
            post(c_workflow_workitems_sync_dead_letters),
        )
        .route(
            "/api/v2/finance/reads/workflow/get_approval",
            get(r_workflow_get_approval),
        )
        .route(
            "/api/v2/finance/reads/workflow/list_approvals",
            get(r_workflow_list_approvals),
        )
        .route(
            "/api/v2/finance/reads/workflow/list_approval_steps",
            get(r_workflow_list_approval_steps),
        )
        .route(
            "/api/v2/finance/reads/workflow/get_work_item",
            get(r_workflow_get_work_item),
        )
        .route(
            "/api/v2/finance/reads/workflow/list_work_items",
            get(r_workflow_list_work_items),
        )
        .route(
            "/api/v2/finance/reads/workflow/get_preview",
            get(r_workflow_get_preview),
        )
        .route(
            "/api/v2/finance/reads/workflow/list_previews",
            get(r_workflow_list_previews),
        )
        .route(
            "/api/v2/finance/reads/workflow/get_policy_set",
            get(r_workflow_get_policy_set),
        )
        .route(
            "/api/v2/finance/reads/workflow/list_policy_decisions",
            get(r_workflow_list_policy_decisions),
        )
        .route(
            "/api/v2/finance/reads/workflow/list_policy_rules",
            get(r_workflow_list_policy_rules),
        )
        .route(
            "/api/v2/finance/reads/workflow/active_set",
            get(r_workflow_active_set),
        )
        .route(
            "/api/v2/finance/reads/workflow/get_set",
            get(r_workflow_get_set),
        )
        .route(
            "/api/v2/finance/reads/workflow/get_decision",
            get(r_workflow_get_decision),
        )
        .route(
            "/api/v2/finance/reads/workflow/list_decisions",
            get(r_workflow_list_decisions),
        )
}
