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

async fn c_inventory_adjust(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.adjust", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_inventory_types_adjustmentspec(c)?;
            Ok(
                crate::finance::inventory::service::adjust(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_inventory_costing_policy_set(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.costing_policy.set", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_costingpolicysetspec(c)?;
            Ok(crate::finance::inventory::service::set_costing_policy(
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

async fn c_inventory_issue(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.issue", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_inventory_types_issuespec(c)?;
            Ok(
                crate::finance::inventory::service::issue(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_inventory_item_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.item.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_itemcreatespec(c)?;
            Ok(
                crate::finance::inventory::service::create_item(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_inventory_item_update(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.item.update", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_itemupdatespec(c)?;
            Ok(
                crate::finance::inventory::service::update_item(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_inventory_location_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.location.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_locationcreatespec(c)?;
            Ok(crate::finance::inventory::service::create_location(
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

async fn c_inventory_receipt(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.receipt", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_receiptspec(c)?;
            Ok(
                crate::finance::inventory::service::receipt(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_inventory_reservation_release(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.reservation.release", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_releasereservationspec(c)?;
            Ok(crate::finance::inventory::service::release_reservation(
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

async fn c_inventory_reserve(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.reserve", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_reservespec(c)?;
            Ok(
                crate::finance::inventory::service::reserve(c.registry, c.ctx, c.key(), spec_v)
                    .await?,
            )
        })
    })
    .await
}

async fn c_inventory_source_document_register(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "inventory.source_document.register",
        |c| {
            Box::pin(async move {
                let spec_v = specs::decode_sourcedocumentregisterspec(c)?;
                Ok(
                    crate::finance::inventory::service::register_source_document(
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

async fn c_inventory_transfer_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.transfer.cancel", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_transfercancelspec(c)?;
            Ok(crate::finance::inventory::service::transfer_cancel(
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

async fn c_inventory_transfer_dispatch(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.transfer.dispatch", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_transferdispatchspec(c)?;
            Ok(crate::finance::inventory::service::transfer_dispatch(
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

async fn c_inventory_transfer_receive(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.transfer.receive", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_transferreceivespec(c)?;
            Ok(crate::finance::inventory::service::transfer_receive(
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

async fn c_inventory_warehouse_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.warehouse.create", |c| {
        Box::pin(async move {
            let spec_v = specs::decode_warehousecreatespec(c)?;
            Ok(crate::finance::inventory::service::create_warehouse(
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

async fn c_inventory_warehouse_deactivate(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        "inventory.warehouse.deactivate",
        |c| {
            Box::pin(async move {
                let spec_v = crate::finance::inventory::types::WarehouseDeactivateSpec {
                    warehouse_id: c.uuid("warehouse_id")?,
                };
                Ok(crate::finance::inventory::service::deactivate_warehouse(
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

async fn c_inventory_replenishment_set(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "inventory.replenishment.set", |c| {
        Box::pin(async move {
            let rule = if c.opt_bool("clear")?.unwrap_or(false) {
                None
            } else {
                Some(crate::finance::inventory::types::ReplenishmentRule {
                    reorder_point: c.decimal("reorder_point")?,
                    reorder_qty: c.decimal("reorder_qty")?,
                    lead_time_days: c.i32("lead_time_days")?,
                    preferred_vendor_party_id: c.opt_uuid("preferred_vendor_party_id")?,
                })
            };
            let spec_v = crate::finance::inventory::types::ReplenishmentSetSpec {
                item_id: c.uuid("item_id")?,
                warehouse_id: c.uuid("warehouse_id")?,
                expected_version: c.i64("expected_version")?,
                rule,
            };
            Ok(crate::finance::inventory::service::set_replenishment(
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

async fn r_inventory_get_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let item_id_v = r.q_uuid_req("item_id")?;
            let v =
                crate::finance::inventory::service::get_item(r.registry, r.ctx, item_id_v).await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_get_balance(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let item_id_v = r.q_uuid_req("item_id")?;
            let warehouse_id_v = r.q_uuid_req("warehouse_id")?;
            let location_id_v = r.q_uuid_req("location_id")?;
            let v = crate::finance::inventory::service::get_balance(
                r.registry,
                r.ctx,
                item_id_v,
                warehouse_id_v,
                location_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_list_balances(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let item_id_v = r.q_uuid("item_id")?;
            let warehouse_id_v = r.q_uuid("warehouse_id")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::inventory::service::list_balances(
                r.registry,
                r.ctx,
                item_id_v,
                warehouse_id_v,
                limit_v,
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

async fn r_inventory_get_movement(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let movement_id_v = r.q_uuid_req("movement_id")?;
            let v =
                crate::finance::inventory::service::get_movement(r.registry, r.ctx, movement_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_list_movements(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let item_id_v = r.q_uuid_req("item_id")?;
            let warehouse_id_v = r.q_uuid("warehouse_id")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::inventory::service::list_movements(
                r.registry,
                r.ctx,
                item_id_v,
                warehouse_id_v,
                limit_v,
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

async fn r_inventory_get_reservation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let reservation_id_v = r.q_uuid_req("reservation_id")?;
            let v = crate::finance::inventory::service::get_reservation(
                r.registry,
                r.ctx,
                reservation_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_list_reservations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let item_id_v = r.q_uuid("item_id")?;
            let warehouse_id_v = r.q_uuid("warehouse_id")?;
            let state_v: Option<crate::finance::inventory::types::ReservationState> =
                r.q_enum("state")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::inventory::service::list_reservations(
                r.registry,
                r.ctx,
                item_id_v,
                warehouse_id_v,
                state_v,
                limit_v,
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

async fn r_inventory_get_transfer(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let transfer_id_v = r.q_uuid_req("transfer_id")?;
            let v =
                crate::finance::inventory::service::get_transfer(r.registry, r.ctx, transfer_id_v)
                    .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_list_transfers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read(state, headers, query, |r| {
        Box::pin(async move {
            let item_id_v = r.q_uuid("item_id")?;
            let state_v: Option<crate::finance::inventory::types::TransferState> =
                r.q_enum("state")?;
            let limit_v = r.limit(wire::DEFAULT_PAGE_LIMIT)?;
            let v = crate::finance::inventory::service::list_transfers(
                r.registry, r.ctx, item_id_v, state_v, limit_v,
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

async fn r_inventory_get_costing_policy(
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
            let v = crate::finance::inventory::service::get_costing_policy(
                r.registry, r.ctx, book_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_get_warehouse(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let warehouse_id_v = r.q_uuid_req("warehouse_id")?;
            let v = crate::finance::inventory::rows::get_warehouse(
                tx,
                &r.ctx.entity_id(),
                &warehouse_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_get_location(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let location_id_v = r.q_uuid_req("location_id")?;
            let v = crate::finance::inventory::rows::get_location(
                tx,
                &r.ctx.entity_id(),
                &location_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_active_costing_policy(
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
            let v = crate::finance::inventory::rows::active_costing_policy(
                tx,
                &r.ctx.entity_id(),
                &book_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_get_source_document(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let source_document_id_v = r.q_uuid_req("source_document_id")?;
            let v = crate::finance::inventory::rows::get_source_document(
                tx,
                &r.ctx.entity_id(),
                &source_document_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_get_source_line(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let source_line_id_v = r.q_uuid_req("source_line_id")?;
            let v = crate::finance::inventory::rows::get_source_line(
                tx,
                &r.ctx.entity_id(),
                &source_line_id_v,
            )
            .await?;
            wire::found(v.map(RowJson::into_json))
        })
    })
    .await
}

async fn r_inventory_list_source_lines(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let source_document_id_v = r.q_uuid_req("source_document_id")?;
            let v = crate::finance::inventory::rows::list_source_lines(
                tx,
                &r.ctx.entity_id(),
                &source_document_id_v,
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
            "/api/v2/finance/commands/inventory.adjust",
            post(c_inventory_adjust),
        )
        .route(
            "/api/v2/finance/commands/inventory.costing_policy.set",
            post(c_inventory_costing_policy_set),
        )
        .route(
            "/api/v2/finance/commands/inventory.issue",
            post(c_inventory_issue),
        )
        .route(
            "/api/v2/finance/commands/inventory.item.create",
            post(c_inventory_item_create),
        )
        .route(
            "/api/v2/finance/commands/inventory.item.update",
            post(c_inventory_item_update),
        )
        .route(
            "/api/v2/finance/commands/inventory.location.create",
            post(c_inventory_location_create),
        )
        .route(
            "/api/v2/finance/commands/inventory.receipt",
            post(c_inventory_receipt),
        )
        .route(
            "/api/v2/finance/commands/inventory.reservation.release",
            post(c_inventory_reservation_release),
        )
        .route(
            "/api/v2/finance/commands/inventory.reserve",
            post(c_inventory_reserve),
        )
        .route(
            "/api/v2/finance/commands/inventory.source_document.register",
            post(c_inventory_source_document_register),
        )
        .route(
            "/api/v2/finance/commands/inventory.transfer.cancel",
            post(c_inventory_transfer_cancel),
        )
        .route(
            "/api/v2/finance/commands/inventory.transfer.dispatch",
            post(c_inventory_transfer_dispatch),
        )
        .route(
            "/api/v2/finance/commands/inventory.transfer.receive",
            post(c_inventory_transfer_receive),
        )
        .route(
            "/api/v2/finance/commands/inventory.warehouse.create",
            post(c_inventory_warehouse_create),
        )
        .route(
            "/api/v2/finance/commands/inventory.warehouse.deactivate",
            post(c_inventory_warehouse_deactivate),
        )
        .route(
            "/api/v2/finance/commands/inventory.replenishment.set",
            post(c_inventory_replenishment_set),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_item",
            get(r_inventory_get_item),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_balance",
            get(r_inventory_get_balance),
        )
        .route(
            "/api/v2/finance/reads/inventory/list_balances",
            get(r_inventory_list_balances),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_movement",
            get(r_inventory_get_movement),
        )
        .route(
            "/api/v2/finance/reads/inventory/list_movements",
            get(r_inventory_list_movements),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_reservation",
            get(r_inventory_get_reservation),
        )
        .route(
            "/api/v2/finance/reads/inventory/list_reservations",
            get(r_inventory_list_reservations),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_transfer",
            get(r_inventory_get_transfer),
        )
        .route(
            "/api/v2/finance/reads/inventory/list_transfers",
            get(r_inventory_list_transfers),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_costing_policy",
            get(r_inventory_get_costing_policy),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_warehouse",
            get(r_inventory_get_warehouse),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_location",
            get(r_inventory_get_location),
        )
        .route(
            "/api/v2/finance/reads/inventory/active_costing_policy",
            get(r_inventory_active_costing_policy),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_source_document",
            get(r_inventory_get_source_document),
        )
        .route(
            "/api/v2/finance/reads/inventory/get_source_line",
            get(r_inventory_get_source_line),
        )
        .route(
            "/api/v2/finance/reads/inventory/list_source_lines",
            get(r_inventory_list_source_lines),
        )
}
