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

async fn c_receivables_allocation_apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "receivables.allocation.apply", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_receivables_types_applyspec(c)?;
            Ok(crate::finance::receivables::service::apply_allocation(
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

async fn c_receivables_allocation_reverse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "receivables.allocation.reverse",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_receivables_types_reversespec(c)?;
                Ok(crate::finance::receivables::service::reverse_allocation(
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

async fn c_receivables_open_item_close(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "receivables.open_item.close", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_receivables_types_closespec(c)?;
            Ok(
                crate::finance::receivables::service::close(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_receivables_open_item_dispute(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "receivables.open_item.dispute", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_disputespec(c)?;
            Ok(
                crate::finance::receivables::service::dispute(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_receivables_open_item_materialize(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "receivables.open_item.materialize",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_receivables_types_materializespec(c)?;
                Ok(crate::finance::receivables::service::materialize_open_item(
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

async fn c_receivables_open_item_promise(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "receivables.open_item.promise", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_promisespec(c)?;
            Ok(
                crate::finance::receivables::service::promise(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_receivables_open_item_resolve_dispute(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "receivables.open_item.resolve_dispute",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_resolvedisputespec(c)?;
                Ok(crate::finance::receivables::service::resolve_dispute(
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

async fn c_receivables_open_item_write_off(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "receivables.open_item.write_off",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_receivables_types_writeoffspec(c)?;
                Ok(crate::finance::receivables::service::write_off(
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

async fn c_receivables_quote_convert(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "receivables.quote.convert", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_convertquotespec(c)?;
            Ok(crate::finance::receivables::service::convert_quote(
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

async fn r_receivables_get_open_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let open_item_id_v = r.q_uuid_req("open_item_id")?;
            let v = crate::finance::receivables::service::get_open_item(
                r.registry,
                r.ctx,
                open_item_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_receivables_get_open_item_by_header(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let origin_header_id_v = r.q_uuid_req("origin_header_id")?;
            let v = crate::finance::receivables::service::get_open_item_by_header(
                r.registry,
                r.ctx,
                origin_header_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_receivables_list_open_items(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let filter_v = r
                .q_spec("filter", specs::decode_receivables_rows_openitemfilter_v)?
                .ok_or_else(|| ApiErr::invalid_field("filter", "missing_required"))?;
            let (items, next) =
                crate::finance::receivables::service::list_open_items(r.registry, r.ctx, filter_v)
                    .await?;
            Ok(wire::paged(
                items.into_iter().map(RowJson::into_json).collect(),
                next,
            ))
        })
    })
    .await
}

async fn r_receivables_get_settlement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let settlement_id_v = r.q_uuid_req("settlement_id")?;
            let v = crate::finance::receivables::service::get_settlement(
                r.registry,
                r.ctx,
                settlement_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_receivables_get_settlement_by_ref(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let kind_v: crate::finance::receivables::types::SettlementKind =
                r.q_enum_req("kind")?;
            let source_ref_v = r.q_string_req("source_ref")?;
            let v = crate::finance::receivables::rows::get_settlement_by_ref(
                tx,
                &r.ctx.entity_id(),
                kind_v,
                &source_ref_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_receivables_get_allocation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let allocation_id_v = r.q_uuid_req("allocation_id")?;
            let v = crate::finance::receivables::rows::get_allocation(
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

async fn r_receivables_get_reversal_of(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let allocation_id_v = r.q_uuid_req("allocation_id")?;
            let v =
                crate::finance::receivables::rows::get_reversal_of(tx, &allocation_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_receivables_list_allocations_for_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let open_item_id_v = r.q_uuid_req("open_item_id")?;
            let v =
                crate::finance::receivables::rows::list_allocations_for_item(tx, &open_item_id_v)
                    .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_receivables_list_allocations_for_settlement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let settlement_id_v = r.q_uuid_req("settlement_id")?;
            let v = crate::finance::receivables::rows::list_allocations_for_settlement(
                tx,
                &settlement_id_v,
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

async fn r_receivables_list_item_events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let open_item_id_v = r.q_uuid_req("open_item_id")?;
            let v =
                crate::finance::receivables::rows::list_item_events(tx, &open_item_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_receivables_get_conversion_by_quote(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let quote_header_id_v = r.q_uuid_req("quote_header_id")?;
            let v = crate::finance::receivables::rows::get_conversion_by_quote(
                tx,
                &r.ctx.entity_id(),
                &quote_header_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_receivables_get_schedule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let header_id_v = r.q_uuid_req("header_id")?;
            let v = crate::finance::receivables::rows::get_schedule(tx, &header_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/receivables.allocation.apply",
            post(c_receivables_allocation_apply),
        )
        .route(
            "/api/v2/finance/commands/receivables.allocation.reverse",
            post(c_receivables_allocation_reverse),
        )
        .route(
            "/api/v2/finance/commands/receivables.open_item.close",
            post(c_receivables_open_item_close),
        )
        .route(
            "/api/v2/finance/commands/receivables.open_item.dispute",
            post(c_receivables_open_item_dispute),
        )
        .route(
            "/api/v2/finance/commands/receivables.open_item.materialize",
            post(c_receivables_open_item_materialize),
        )
        .route(
            "/api/v2/finance/commands/receivables.open_item.promise",
            post(c_receivables_open_item_promise),
        )
        .route(
            "/api/v2/finance/commands/receivables.open_item.resolve_dispute",
            post(c_receivables_open_item_resolve_dispute),
        )
        .route(
            "/api/v2/finance/commands/receivables.open_item.write_off",
            post(c_receivables_open_item_write_off),
        )
        .route(
            "/api/v2/finance/commands/receivables.quote.convert",
            post(c_receivables_quote_convert),
        )
        .route(
            "/api/v2/finance/reads/receivables/get_open_item",
            get(r_receivables_get_open_item),
        )
        .route(
            "/api/v2/finance/reads/receivables/get_open_item_by_header",
            get(r_receivables_get_open_item_by_header),
        )
        .route(
            "/api/v2/finance/reads/receivables/list_open_items",
            get(r_receivables_list_open_items),
        )
        .route(
            "/api/v2/finance/reads/receivables/get_settlement",
            get(r_receivables_get_settlement),
        )
        .route(
            "/api/v2/finance/reads/receivables/get_settlement_by_ref",
            get(r_receivables_get_settlement_by_ref),
        )
        .route(
            "/api/v2/finance/reads/receivables/get_allocation",
            get(r_receivables_get_allocation),
        )
        .route(
            "/api/v2/finance/reads/receivables/get_reversal_of",
            get(r_receivables_get_reversal_of),
        )
        .route(
            "/api/v2/finance/reads/receivables/list_allocations_for_item",
            get(r_receivables_list_allocations_for_item),
        )
        .route(
            "/api/v2/finance/reads/receivables/list_allocations_for_settlement",
            get(r_receivables_list_allocations_for_settlement),
        )
        .route(
            "/api/v2/finance/reads/receivables/list_item_events",
            get(r_receivables_list_item_events),
        )
        .route(
            "/api/v2/finance/reads/receivables/get_conversion_by_quote",
            get(r_receivables_get_conversion_by_quote),
        )
        .route(
            "/api/v2/finance/reads/receivables/get_schedule",
            get(r_receivables_get_schedule),
        )
}
