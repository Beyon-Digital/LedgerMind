//! HC04 typed v2 surface, sales domain: the sales order commands.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use rust_decimal::Decimal;
use serde_json::Value;

use crate::api::v2::wire::{
    self, decimal_field, list_field, opt_bool_field, opt_date_field, opt_decimal_field,
    opt_i64_field, opt_string_field, opt_uuid_field, string_field, uuid_field, ApiErr,
};
use crate::finance::sales::service;
use crate::finance::sales::types::{
    SalesLineSpec, SalesOrderCancelSpec, SalesOrderCloseSpec, SalesOrderConfirmSpec,
    SalesOrderCreateSpec, SalesOrderUpdateSpec,
};
use crate::AppState;

fn decode_line(v: &Value) -> Result<SalesLineSpec, ApiErr> {
    Ok(SalesLineSpec {
        catalog_item_id: opt_uuid_field(v, "catalog_item_id")?,
        description: string_field(v, "description")?,
        uom_code: opt_string_field(v, "uom_code")?,
        ordered_qty: decimal_field(v, "ordered_qty")?,
        unit_price: decimal_field(v, "unit_price")?,
        discount_percent: opt_decimal_field(v, "discount_percent")?.unwrap_or(Decimal::ZERO),
        tax_code: opt_string_field(v, "tax_code")?,
    })
}

fn decode_create(c: &wire::Cmd<'_>) -> Result<SalesOrderCreateSpec, ApiErr> {
    let v = c.payload;
    Ok(SalesOrderCreateSpec {
        book_id: opt_uuid_field(v, "book_id")?,
        party_id: uuid_field(v, "party_id")?,
        order_ref: opt_string_field(v, "order_ref")?,
        order_date: c.date("order_date")?,
        requested_date: opt_date_field(v, "requested_date")?,
        currency: opt_string_field(v, "currency")?,
        warehouse_id: opt_uuid_field(v, "warehouse_id")?,
        reserve_stock: opt_bool_field(v, "reserve_stock")?.unwrap_or(false),
        memo: opt_string_field(v, "memo")?,
        lines: list_field(v, "lines", decode_line)?,
    })
}

fn decode_update(c: &wire::Cmd<'_>) -> Result<SalesOrderUpdateSpec, ApiErr> {
    let v = c.payload;
    Ok(SalesOrderUpdateSpec {
        sales_order_id: uuid_field(v, "sales_order_id")?,
        expected_version: c.i64("expected_version")?,
        party_id: uuid_field(v, "party_id")?,
        order_ref: opt_string_field(v, "order_ref")?,
        order_date: c.date("order_date")?,
        requested_date: opt_date_field(v, "requested_date")?,
        warehouse_id: opt_uuid_field(v, "warehouse_id")?,
        reserve_stock: opt_bool_field(v, "reserve_stock")?.unwrap_or(false),
        memo: opt_string_field(v, "memo")?,
        lines: list_field(v, "lines", decode_line)?,
    })
}

async fn c_sales_order_create(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "sales.order.create", |c| {
        Box::pin(async move {
            let spec = decode_create(c)?;
            Ok(service::create_order(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

async fn c_sales_order_update(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "sales.order.update", |c| {
        Box::pin(async move {
            let spec = decode_update(c)?;
            Ok(service::update_order(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

async fn c_sales_order_confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "sales.order.confirm", |c| {
        Box::pin(async move {
            let spec = SalesOrderConfirmSpec {
                sales_order_id: c.uuid("sales_order_id")?,
                expected_version: c.opt_i64("expected_version")?,
            };
            Ok(service::confirm_order(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

async fn c_sales_order_cancel(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "sales.order.cancel", |c| {
        Box::pin(async move {
            let spec = SalesOrderCancelSpec {
                sales_order_id: c.uuid("sales_order_id")?,
                expected_version: c.opt_i64("expected_version")?,
                reason: c.opt_string("reason")?,
            };
            Ok(service::cancel_order(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

async fn c_sales_order_close(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, "sales.order.close", |c| {
        Box::pin(async move {
            let spec = SalesOrderCloseSpec {
                sales_order_id: c.uuid("sales_order_id")?,
                expected_version: c.opt_i64("expected_version")?,
                reason: c.opt_string("reason")?,
            };
            Ok(service::close_order(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/sales.order.cancel",
            post(c_sales_order_cancel),
        )
        .route(
            "/api/v2/finance/commands/sales.order.close",
            post(c_sales_order_close),
        )
        .route(
            "/api/v2/finance/commands/sales.order.confirm",
            post(c_sales_order_confirm),
        )
        .route(
            "/api/v2/finance/commands/sales.order.create",
            post(c_sales_order_create),
        )
        .route(
            "/api/v2/finance/commands/sales.order.update",
            post(c_sales_order_update),
        )
}
