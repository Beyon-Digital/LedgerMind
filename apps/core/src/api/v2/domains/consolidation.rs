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

async fn c_consolidation_elimination_rule_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "consolidation.elimination_rule.create",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_eliminationrulecreatespec(c)?;
                Ok(
                    crate::finance::consolidation::service::elimination_rule_create(
                        c.registry,
                        c.ctx,
                        c.key(),
                        spec_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_consolidation_elimination_rule_retire(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "consolidation.elimination_rule.retire",
        |c| {
            Box::pin(async move {
                let rule_id_v = c.uuid("rule_id")?;
                Ok(
                    crate::finance::consolidation::service::elimination_rule_retire(
                        c.registry,
                        c.ctx,
                        c.key(),
                        rule_id_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_consolidation_elimination_rule_review(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "consolidation.elimination_rule.review",
        |c| {
            Box::pin(async move {
                let rule_id_v = c.uuid("rule_id")?;
                Ok(
                    crate::finance::consolidation::service::elimination_rule_review(
                        c.registry,
                        c.ctx,
                        c.key(),
                        rule_id_v,
                    )
                    .await?,
                )
            })
        },
    )
    .await
}

async fn c_consolidation_group_activate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "consolidation.group.activate", |c| {
        Box::pin(async move {
            let cons_group_id_v = c.uuid("cons_group_id")?;
            Ok(crate::finance::consolidation::service::group_activate(
                c.registry,
                c.ctx,
                c.key(),
                cons_group_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_consolidation_group_archive(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "consolidation.group.archive", |c| {
        Box::pin(async move {
            let cons_group_id_v = c.uuid("cons_group_id")?;
            Ok(crate::finance::consolidation::service::group_archive(
                c.registry,
                c.ctx,
                c.key(),
                cons_group_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_consolidation_group_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "consolidation.group.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_groupcreatespec(c)?;
            Ok(crate::finance::consolidation::service::group_create(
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

async fn c_consolidation_mapping_put(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "consolidation.mapping.put", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_mappingputspec(c)?;
            Ok(crate::finance::consolidation::service::mapping_put(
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

async fn c_consolidation_mapping_retire(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "consolidation.mapping.retire", |c| {
        Box::pin(async move {
            let cons_group_id_v = c.uuid("cons_group_id")?;
            let source_entity_id_v = c.uuid("source_entity_id")?;
            let source_account_number_v = c.string("source_account_number")?;
            Ok(crate::finance::consolidation::service::mapping_retire(
                c.registry,
                c.ctx,
                c.key(),
                cons_group_id_v,
                source_entity_id_v,
                source_account_number_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_consolidation_member_add(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "consolidation.member.add", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_memberaddspec(c)?;
            Ok(crate::finance::consolidation::service::member_add(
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

async fn c_consolidation_member_remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "consolidation.member.remove", |c| {
        Box::pin(async move {
            let member_id_v = c.uuid("member_id")?;
            Ok(crate::finance::consolidation::service::member_remove(
                c.registry,
                c.ctx,
                c.key(),
                member_id_v,
            )
            .await?)
        })
    })
    .await
}

async fn c_consolidation_member_update(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "consolidation.member.update", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_memberupdatespec(c)?;
            Ok(crate::finance::consolidation::service::member_update(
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

async fn c_consolidation_run_execute(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "consolidation.run.execute", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_runexecutespec(c)?;
            Ok(crate::finance::consolidation::service::run_execute(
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

async fn r_consolidation_get_group(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let cons_group_id_v = r.q_uuid_req("cons_group_id")?;
            let v = crate::finance::consolidation::service::get_group(
                r.registry,
                r.ctx,
                cons_group_id_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_consolidation_list_groups(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::consolidation::rows::list_groups(
                tx,
                r.q_string("status")?.as_deref(),
                r.cursor()?.as_deref(),
                limit_v,
            )
            .await?;
            let next = if v.len() as i64 == limit_v {
                v.last().map(|g| g.cons_group_id.to_string())
            } else {
                None
            };
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                next,
            ))
        })
    })
    .await
}

async fn r_consolidation_get_run(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v = crate::finance::consolidation::service::get_run(r.registry, r.ctx, run_id_v)
                .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_consolidation_list_runs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let cons_group_id_v = r.q_uuid_req("cons_group_id")?;
            let v = crate::finance::consolidation::service::list_runs(
                r.registry,
                r.ctx,
                cons_group_id_v,
            )
            .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_consolidation_list_members(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let cons_group_id_v = r.q_uuid_req("cons_group_id")?;
            let v = crate::finance::consolidation::rows::list_members(tx, &cons_group_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_consolidation_get_member(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let member_id_v = r.q_uuid_req("member_id")?;
            let v = crate::finance::consolidation::rows::get_member(tx, &member_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_consolidation_list_mappings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let cons_group_id_v = r.q_uuid_req("cons_group_id")?;
            let v =
                crate::finance::consolidation::rows::list_mappings(tx, &cons_group_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_consolidation_list_rules(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let cons_group_id_v = r.q_uuid_req("cons_group_id")?;
            let v = crate::finance::consolidation::rows::list_rules(tx, &cons_group_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_consolidation_get_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let rule_id_v = r.q_uuid_req("rule_id")?;
            let v = crate::finance::consolidation::rows::get_rule(tx, &rule_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_consolidation_list_run_sources(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v = crate::finance::consolidation::rows::list_run_sources(tx, &run_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_consolidation_drilldown_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let cons_group_id_v = r.q_uuid_req("cons_group_id")?;
            let run_id_v = r.q_uuid_req("run_id")?;
            let group_account_number_v = r.q_string("group_account_number")?;
            let v = crate::finance::consolidation::rows::drilldown_lines(
                tx,
                &cons_group_id_v,
                &run_id_v,
                group_account_number_v.as_deref(),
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

async fn r_consolidation_list_run_eliminations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let run_id_v = r.q_uuid_req("run_id")?;
            let v =
                crate::finance::consolidation::rows::list_run_eliminations(tx, &run_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_consolidation_read_source(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let member_v = r
                .q_spec("member", specs::decode_consmember_v)?
                .ok_or_else(|| ApiErr::invalid_field("member", "missing_required"))?;
            let cutoff_v = r.q_date_req("cutoff")?;
            let v = crate::finance::consolidation::snapshot::read_source(tx, &member_v, &cutoff_v)
                .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_consolidation_current_head(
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
            let v = crate::finance::consolidation::snapshot::current_head(tx, &book_id_v).await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/consolidation.elimination_rule.create",
            post(c_consolidation_elimination_rule_create),
        )
        .route(
            "/api/v2/finance/commands/consolidation.elimination_rule.retire",
            post(c_consolidation_elimination_rule_retire),
        )
        .route(
            "/api/v2/finance/commands/consolidation.elimination_rule.review",
            post(c_consolidation_elimination_rule_review),
        )
        .route(
            "/api/v2/finance/commands/consolidation.group.activate",
            post(c_consolidation_group_activate),
        )
        .route(
            "/api/v2/finance/commands/consolidation.group.archive",
            post(c_consolidation_group_archive),
        )
        .route(
            "/api/v2/finance/commands/consolidation.group.create",
            post(c_consolidation_group_create),
        )
        .route(
            "/api/v2/finance/commands/consolidation.mapping.put",
            post(c_consolidation_mapping_put),
        )
        .route(
            "/api/v2/finance/commands/consolidation.mapping.retire",
            post(c_consolidation_mapping_retire),
        )
        .route(
            "/api/v2/finance/commands/consolidation.member.add",
            post(c_consolidation_member_add),
        )
        .route(
            "/api/v2/finance/commands/consolidation.member.remove",
            post(c_consolidation_member_remove),
        )
        .route(
            "/api/v2/finance/commands/consolidation.member.update",
            post(c_consolidation_member_update),
        )
        .route(
            "/api/v2/finance/commands/consolidation.run.execute",
            post(c_consolidation_run_execute),
        )
        .route(
            "/api/v2/finance/reads/consolidation/get_group",
            get(r_consolidation_get_group),
        )
        .route(
            "/api/v2/finance/reads/consolidation/list_groups",
            get(r_consolidation_list_groups),
        )
        .route(
            "/api/v2/finance/reads/consolidation/get_run",
            get(r_consolidation_get_run),
        )
        .route(
            "/api/v2/finance/reads/consolidation/list_runs",
            get(r_consolidation_list_runs),
        )
        .route(
            "/api/v2/finance/reads/consolidation/list_members",
            get(r_consolidation_list_members),
        )
        .route(
            "/api/v2/finance/reads/consolidation/get_member",
            get(r_consolidation_get_member),
        )
        .route(
            "/api/v2/finance/reads/consolidation/list_mappings",
            get(r_consolidation_list_mappings),
        )
        .route(
            "/api/v2/finance/reads/consolidation/list_rules",
            get(r_consolidation_list_rules),
        )
        .route(
            "/api/v2/finance/reads/consolidation/get_rule",
            get(r_consolidation_get_rule),
        )
        .route(
            "/api/v2/finance/reads/consolidation/list_run_sources",
            get(r_consolidation_list_run_sources),
        )
        .route(
            "/api/v2/finance/reads/consolidation/drilldown_lines",
            get(r_consolidation_drilldown_lines),
        )
        .route(
            "/api/v2/finance/reads/consolidation/list_run_eliminations",
            get(r_consolidation_list_run_eliminations),
        )
        .route(
            "/api/v2/finance/reads/consolidation/read_source",
            get(r_consolidation_read_source),
        )
        .route(
            "/api/v2/finance/reads/consolidation/current_head",
            get(r_consolidation_current_head),
        )
}
