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

async fn c_payables_allocation_apply(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.allocation.apply", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_payables_types_applyspec(c)?;
            Ok(crate::finance::payables::service::apply_allocation(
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

async fn c_payables_allocation_reverse(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.allocation.reverse", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_payables_types_reversespec(c)?;
            Ok(crate::finance::payables::service::reverse_allocation(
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

async fn c_payables_bill_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.bill.cancel", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_payables_types_cancelspec(c)?;
            Ok(
                crate::finance::payables::service::cancel_bill(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_payables_bill_decide(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.bill.decide", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_payables_types_decidespec(c)?;
            Ok(
                crate::finance::payables::service::decide_bill(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_payables_bill_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.bill.post", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_payables_types_postspec(c)?;
            Ok(
                crate::finance::payables::service::post_bill(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_payables_bill_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.bill.register", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_payables_types_registerspec(c)?;
            Ok(
                crate::finance::payables::service::register_bill(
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

async fn c_payables_bill_resolve_duplicate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "payables.bill.resolve_duplicate",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_payables_types_resolveduplicatespec(c)?;
                Ok(crate::finance::payables::service::resolve_duplicate_bill(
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

async fn c_payables_bill_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.bill.submit", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_payables_types_submitspec(c)?;
            Ok(
                crate::finance::payables::service::submit_bill(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_payables_open_item_close(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.open_item.close", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_payables_types_closespec(c)?;
            Ok(
                crate::finance::payables::service::close(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_payables_open_item_hold(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.open_item.hold", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_holdspec(c)?;
            Ok(crate::finance::payables::service::hold(c.registry, c.ctx, c.key(), spec_v).await?)
        })
    })
    .await
}

async fn c_payables_open_item_materialize(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "payables.open_item.materialize",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_payables_types_materializespec(c)?;
                Ok(crate::finance::payables::service::materialize_open_item(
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

async fn c_payables_open_item_release_hold(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "payables.open_item.release_hold",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_releaseholdspec(c)?;
                Ok(crate::finance::payables::service::release_hold(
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

async fn c_payables_open_item_write_off(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "payables.open_item.write_off", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_payables_types_writeoffspec(c)?;
            Ok(
                crate::finance::payables::service::write_off(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn r_payables_get_bill(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let bill_id_v = r.q_uuid_req("bill_id")?;
            let v =
                crate::finance::payables::service::get_bill(r.registry, r.ctx, bill_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_payables_list_bills(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let filter_v = r
                .q_spec("filter", specs::decode_billfilter_v)?
                .ok_or_else(|| ApiErr::invalid_field("filter", "missing_required"))?;
            let (items, next) =
                crate::finance::payables::service::list_bills(r.registry, r.ctx, filter_v).await?;
            Ok(wire::paged(
                items.into_iter().map(RowJson::into_json).collect(),
                next,
            ))
        })
    })
    .await
}

async fn r_payables_get_open_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let open_item_id_v = r.q_uuid_req("open_item_id")?;
            let v =
                crate::finance::payables::service::get_open_item(r.registry, r.ctx, open_item_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_payables_get_open_item_by_header(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let origin_header_id_v = r.q_uuid_req("origin_header_id")?;
            let v = crate::finance::payables::service::get_open_item_by_header(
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

async fn r_payables_list_open_items(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let filter_v = r
                .q_spec("filter", specs::decode_payables_rows_openitemfilter_v)?
                .ok_or_else(|| ApiErr::invalid_field("filter", "missing_required"))?;
            let (items, next) =
                crate::finance::payables::service::list_open_items(r.registry, r.ctx, filter_v)
                    .await?;
            Ok(wire::paged(
                items.into_iter().map(RowJson::into_json).collect(),
                next,
            ))
        })
    })
    .await
}

async fn r_payables_get_settlement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let settlement_id_v = r.q_uuid_req("settlement_id")?;
            let v = crate::finance::payables::service::get_settlement(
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

async fn r_payables_vendor_statement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let party_id_v = r.q_uuid_req("party_id")?;
            let v =
                crate::finance::payables::service::vendor_statement(r.registry, r.ctx, party_id_v)
                    .await?;
            Ok(RowJson::into_json(v))
        })
    })
    .await
}

async fn r_payables_get_bill_by_ref(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let party_id_v = r.q_uuid_req("party_id")?;
            let vendor_ref_norm_v = r.q_string_req("vendor_ref_norm")?;
            let v = crate::finance::payables::rows::get_bill_by_ref(
                tx,
                &r.ctx.entity_id(),
                &party_id_v,
                &vendor_ref_norm_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_payables_get_bill_by_header(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let header_id_v = r.q_uuid_req("header_id")?;
            let v = crate::finance::payables::rows::get_bill_by_header(
                tx,
                &r.ctx.entity_id(),
                &header_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_payables_list_bills_by_ref(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let party_id_v = r.q_uuid_req("party_id")?;
            let vendor_ref_norm_v = r.q_string_req("vendor_ref_norm")?;
            let v = crate::finance::payables::rows::list_bills_by_ref(
                tx,
                &r.ctx.entity_id(),
                &party_id_v,
                &vendor_ref_norm_v,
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

async fn r_payables_list_duplicate_candidates(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let party_id_v = r.q_uuid_req("party_id")?;
            let currency_v = r.q_string_req("currency")?;
            let declared_total_v = wire::money_v(&Value::String(r.q_string_req("declared_total")?))
                .map_err(|e| e.field("declared_total"))?;
            let vendor_invoice_date_v = r.q_date_req("vendor_invoice_date")?;
            let window_days_v = i32::try_from(r.q_i64_req("window_days")?).unwrap_or(0);
            let exclude_header_id_v = r.q_uuid_req("exclude_header_id")?;
            let v = crate::finance::payables::rows::list_duplicate_candidates(
                tx,
                &r.ctx.entity_id(),
                &party_id_v,
                &currency_v,
                &declared_total_v,
                &vendor_invoice_date_v,
                window_days_v,
                &exclude_header_id_v,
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

async fn r_payables_list_bill_events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let bill_id_v = r.q_uuid_req("bill_id")?;
            let v = crate::finance::payables::rows::list_bill_events(tx, &bill_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_payables_get_allocation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let allocation_id_v = r.q_uuid_req("allocation_id")?;
            let v = crate::finance::payables::rows::get_allocation(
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

async fn r_payables_get_reversal_of(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let allocation_id_v = r.q_uuid_req("allocation_id")?;
            let v = crate::finance::payables::rows::get_reversal_of(tx, &allocation_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_payables_list_allocations_for_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let open_item_id_v = r.q_uuid_req("open_item_id")?;
            let v = crate::finance::payables::rows::list_allocations_for_item(tx, &open_item_id_v)
                .await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_payables_list_allocations_for_settlement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let settlement_id_v = r.q_uuid_req("settlement_id")?;
            let v = crate::finance::payables::rows::list_allocations_for_settlement(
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

async fn r_payables_list_item_events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let open_item_id_v = r.q_uuid_req("open_item_id")?;
            let v = crate::finance::payables::rows::list_item_events(tx, &open_item_id_v).await?;
            Ok(wire::paged(
                v.into_iter().map(RowJson::into_json).collect(),
                r.cursor()?,
            ))
        })
    })
    .await
}

async fn r_payables_get_schedule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let header_id_v = r.q_uuid_req("header_id")?;
            let v = crate::finance::payables::rows::get_schedule(tx, &header_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_payables_list_settlements_for_party(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let party_id_v = r.q_uuid_req("party_id")?;
            let v = crate::finance::payables::rows::list_settlements_for_party(
                tx,
                &r.ctx.entity_id(),
                &party_id_v,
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

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/payables.allocation.apply",
            post(c_payables_allocation_apply),
        )
        .route(
            "/api/v2/finance/commands/payables.allocation.reverse",
            post(c_payables_allocation_reverse),
        )
        .route(
            "/api/v2/finance/commands/payables.bill.cancel",
            post(c_payables_bill_cancel),
        )
        .route(
            "/api/v2/finance/commands/payables.bill.decide",
            post(c_payables_bill_decide),
        )
        .route(
            "/api/v2/finance/commands/payables.bill.post",
            post(c_payables_bill_post),
        )
        .route(
            "/api/v2/finance/commands/payables.bill.register",
            post(c_payables_bill_register),
        )
        .route(
            "/api/v2/finance/commands/payables.bill.resolve_duplicate",
            post(c_payables_bill_resolve_duplicate),
        )
        .route(
            "/api/v2/finance/commands/payables.bill.submit",
            post(c_payables_bill_submit),
        )
        .route(
            "/api/v2/finance/commands/payables.open_item.close",
            post(c_payables_open_item_close),
        )
        .route(
            "/api/v2/finance/commands/payables.open_item.hold",
            post(c_payables_open_item_hold),
        )
        .route(
            "/api/v2/finance/commands/payables.open_item.materialize",
            post(c_payables_open_item_materialize),
        )
        .route(
            "/api/v2/finance/commands/payables.open_item.release_hold",
            post(c_payables_open_item_release_hold),
        )
        .route(
            "/api/v2/finance/commands/payables.open_item.write_off",
            post(c_payables_open_item_write_off),
        )
        .route(
            "/api/v2/finance/reads/payables/get_bill",
            get(r_payables_get_bill),
        )
        .route(
            "/api/v2/finance/reads/payables/list_bills",
            get(r_payables_list_bills),
        )
        .route(
            "/api/v2/finance/reads/payables/get_open_item",
            get(r_payables_get_open_item),
        )
        .route(
            "/api/v2/finance/reads/payables/get_open_item_by_header",
            get(r_payables_get_open_item_by_header),
        )
        .route(
            "/api/v2/finance/reads/payables/list_open_items",
            get(r_payables_list_open_items),
        )
        .route(
            "/api/v2/finance/reads/payables/get_settlement",
            get(r_payables_get_settlement),
        )
        .route(
            "/api/v2/finance/reads/payables/vendor_statement",
            get(r_payables_vendor_statement),
        )
        .route(
            "/api/v2/finance/reads/payables/get_bill_by_ref",
            get(r_payables_get_bill_by_ref),
        )
        .route(
            "/api/v2/finance/reads/payables/get_bill_by_header",
            get(r_payables_get_bill_by_header),
        )
        .route(
            "/api/v2/finance/reads/payables/list_bills_by_ref",
            get(r_payables_list_bills_by_ref),
        )
        .route(
            "/api/v2/finance/reads/payables/list_duplicate_candidates",
            get(r_payables_list_duplicate_candidates),
        )
        .route(
            "/api/v2/finance/reads/payables/list_bill_events",
            get(r_payables_list_bill_events),
        )
        .route(
            "/api/v2/finance/reads/payables/get_allocation",
            get(r_payables_get_allocation),
        )
        .route(
            "/api/v2/finance/reads/payables/get_reversal_of",
            get(r_payables_get_reversal_of),
        )
        .route(
            "/api/v2/finance/reads/payables/list_allocations_for_item",
            get(r_payables_list_allocations_for_item),
        )
        .route(
            "/api/v2/finance/reads/payables/list_allocations_for_settlement",
            get(r_payables_list_allocations_for_settlement),
        )
        .route(
            "/api/v2/finance/reads/payables/list_item_events",
            get(r_payables_list_item_events),
        )
        .route(
            "/api/v2/finance/reads/payables/get_schedule",
            get(r_payables_get_schedule),
        )
        .route(
            "/api/v2/finance/reads/payables/list_settlements_for_party",
            get(r_payables_list_settlements_for_party),
        )
}
