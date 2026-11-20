//! The command surface of `finance::sales`: every write is a typed command
//! through `uow::execute` (receipt, effects and audit in the same transaction).
//! No command here declares a `posting` scope: a sales order commits nothing to
//! the ledger. Stock leaves and cost of goods sold posts through deliveries,
//! which are a later slice.
//!
//! Capability mapping: create, update, confirm, cancel and close need
//! `invoice:draft`. Reads are in `api::v2::suite::reads` (`sales/list_orders`,
//! `sales/get_order`).

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{roles::capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::error::SalesError;
use super::orders;
use super::types::*;

pub const OP_ORDER_CREATE: &str = "sales.order.create";
pub const OP_ORDER_UPDATE: &str = "sales.order.update";
pub const OP_ORDER_CONFIRM: &str = "sales.order.confirm";
pub const OP_ORDER_CANCEL: &str = "sales.order.cancel";
pub const OP_ORDER_CLOSE: &str = "sales.order.close";

const EFFECT_ORDER: &str = "SALES_ORDER";

fn require(ctx: &ResolvedExecutionContext, cap: &str) -> Result<(), SalesError> {
    if !ctx.has_capability(cap) {
        return Err(SalesError::forbidden(format!("capability:{cap}")));
    }
    Ok(())
}

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        // A sales order commits nothing to the ledger.
        posting: None,
    }
}

fn order_effect(order: &SalesOrder) -> NewEffect {
    NewEffect {
        effect_kind: EFFECT_ORDER.to_string(),
        effect_key: "order:0".into(),
        target_book_id: Some(order.book_id),
        target: Some(order.sales_order_id.to_string()),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref: Some(order.sales_order_id.to_string()),
    }
}

fn order_id_of(order: &SalesOrder) -> BusinessId {
    BusinessId {
        kind: "SALES_ORDER".to_string(),
        id: order.sales_order_id.to_string(),
    }
}

fn money(d: &Decimal) -> serde_json::Value {
    crate::render::format_money(d).into()
}

fn opt_u(v: Option<Uuid>) -> serde_json::Value {
    v.map(|u| u.to_string().into())
        .unwrap_or(serde_json::Value::Null)
}

fn opt_s(v: &Option<String>) -> serde_json::Value {
    v.clone()
        .map(serde_json::Value::String)
        .unwrap_or(serde_json::Value::Null)
}

// ---------------------------------------------------------------------------
// JSON views
// ---------------------------------------------------------------------------

pub fn order_json(o: &SalesOrder) -> serde_json::Value {
    serde_json::json!({
        "sales_order_id": o.sales_order_id.to_string(),
        "entity_id": o.entity_id.to_string(),
        "book_id": o.book_id.to_string(),
        "party_id": o.party_id.to_string(),
        "order_number": opt_s(&o.order_number),
        "order_ref": opt_s(&o.order_ref),
        "order_date": o.order_date.to_db_string(),
        "requested_date": o.requested_date.map(|d| d.to_db_string()),
        "currency": o.currency,
        "warehouse_id": opt_u(o.warehouse_id),
        "lifecycle": o.lifecycle.as_str(),
        "reserve_stock": o.reserve_stock,
        "ordered_total": money(&o.ordered_total),
        "memo": opt_s(&o.memo),
        "confirmed_at": o.confirmed_at.map(|t| t.to_rfc3339()),
        "closed_at": o.closed_at.map(|t| t.to_rfc3339()),
        "row_version": o.row_version,
    })
}

pub fn line_json(l: &SalesLine) -> serde_json::Value {
    serde_json::json!({
        "sales_line_id": l.sales_line_id.to_string(),
        "seq": l.seq,
        "catalog_item_id": opt_u(l.catalog_item_id),
        "inv_item_id": opt_u(l.inv_item_id),
        "description": l.description,
        "uom_code": opt_s(&l.uom_code),
        "ordered_qty": l.ordered_qty.normalize().to_string(),
        "base_qty_per_uom": l.base_qty_per_uom.map(|d| d.normalize().to_string()),
        "unit_price": l.unit_price.normalize().to_string(),
        "discount_percent": l.discount_percent.normalize().to_string(),
        "tax_code": opt_s(&l.tax_code),
        "extended_amount": money(&l.extended_amount),
        "delivered_qty": l.delivered_qty.normalize().to_string(),
        "returned_qty": l.returned_qty.normalize().to_string(),
        "cancelled_qty": l.cancelled_qty.normalize().to_string(),
        "net_delivered": l.net_delivered().normalize().to_string(),
        "outstanding": l.outstanding().normalize().to_string(),
        "reservation_id": opt_u(l.reservation_id),
        "row_version": l.row_version,
    })
}

fn credit_json(w: &Option<CreditWarning>) -> serde_json::Value {
    match w {
        None => serde_json::Value::Null,
        Some(w) => serde_json::json!({
            "credit_limit": money(&w.credit_limit),
            "open_receivables": money(&w.open_receivables),
            "open_orders": money(&w.open_orders),
            "exposure": money(&w.exposure()),
        }),
    }
}

fn spec_lines_json(lines: &[SalesLineSpec]) -> Vec<serde_json::Value> {
    lines
        .iter()
        .map(|l| {
            serde_json::json!({
                "catalog_item_id": opt_u(l.catalog_item_id),
                "description": l.description,
                "uom_code": opt_s(&l.uom_code),
                "ordered_qty": l.ordered_qty.to_string(),
                "unit_price": l.unit_price.to_string(),
                "discount_percent": l.discount_percent.to_string(),
                "tax_code": opt_s(&l.tax_code),
            })
        })
        .collect()
}

fn order_result(order: &SalesOrder, lines: &[SalesLine]) -> serde_json::Value {
    serde_json::json!({
        "order": order_json(order),
        "lines": lines.iter().map(line_json).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

/// `sales.order.create` — a DRAFT order. `invoice:draft`.
pub async fn create_order(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SalesOrderCreateSpec,
) -> Result<Execution, SalesError> {
    require(ctx, capability::INVOICE_DRAFT)?;
    let env = envelope(
        ctx,
        OP_ORDER_CREATE,
        idempotency_key,
        serde_json::json!({
            "book_id": opt_u(spec.book_id),
            "party_id": spec.party_id.to_string(),
            "order_ref": spec.order_ref,
            "order_date": spec.order_date.to_db_string(),
            "requested_date": spec.requested_date.map(|d| d.to_db_string()),
            "currency": spec.currency,
            "warehouse_id": opt_u(spec.warehouse_id),
            "reserve_stock": spec.reserve_stock,
            "memo": spec.memo,
            "lines": spec_lines_json(&spec.lines),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::create(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SalesError::into_command)?;
            let mut result = order_result(&out.order, &out.lines);
            result["deduplicated"] = out.deduplicated.into();
            Ok(uow::succeeded(
                result,
                vec![order_id_of(&out.order)],
                vec![order_effect(&out.order)],
            ))
        })
    })
    .await
    .map_err(SalesError::from)
}

/// `sales.order.update` — replace a draft's terms and lines at the version the
/// caller read. `invoice:draft`.
pub async fn update_order(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SalesOrderUpdateSpec,
) -> Result<Execution, SalesError> {
    require(ctx, capability::INVOICE_DRAFT)?;
    let env = envelope(
        ctx,
        OP_ORDER_UPDATE,
        idempotency_key,
        serde_json::json!({
            "sales_order_id": spec.sales_order_id.to_string(),
            "expected_version": spec.expected_version,
            "party_id": spec.party_id.to_string(),
            "order_ref": spec.order_ref,
            "order_date": spec.order_date.to_db_string(),
            "requested_date": spec.requested_date.map(|d| d.to_db_string()),
            "warehouse_id": opt_u(spec.warehouse_id),
            "reserve_stock": spec.reserve_stock,
            "memo": spec.memo,
            "lines": spec_lines_json(&spec.lines),
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::update(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SalesError::into_command)?;
            Ok(uow::succeeded(
                order_result(&out.order, &out.lines),
                vec![order_id_of(&out.order)],
                vec![order_effect(&out.order)],
            ))
        })
    })
    .await
    .map_err(SalesError::from)
}

/// `sales.order.confirm` — DRAFT to CONFIRMED: numbered, stock links frozen,
/// stock earmarked when asked, credit position reported. `invoice:draft`.
pub async fn confirm_order(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SalesOrderConfirmSpec,
) -> Result<Execution, SalesError> {
    require(ctx, capability::INVOICE_DRAFT)?;
    let env = envelope(
        ctx,
        OP_ORDER_CONFIRM,
        idempotency_key,
        serde_json::json!({
            "sales_order_id": spec.sales_order_id.to_string(),
            "expected_version": spec.expected_version,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::confirm(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SalesError::into_command)?;
            let mut result = order_result(&out.order, &out.lines);
            result["credit_warning"] = credit_json(&out.credit_warning);
            result["reservations"] = out
                .reservations
                .iter()
                .map(|r| r.to_string())
                .collect::<Vec<_>>()
                .into();
            Ok(uow::succeeded(
                result,
                vec![order_id_of(&out.order)],
                vec![order_effect(&out.order)],
            ))
        })
    })
    .await
    .map_err(SalesError::from)
}

fn end_result(out: &orders::EndOutcome) -> serde_json::Value {
    let mut result = order_result(&out.order, &out.lines);
    result["released"] = out
        .released
        .iter()
        .map(|r| {
            serde_json::json!({
                "sales_line_id": r.sales_line_id.to_string(),
                "reservation_id": r.reservation_id.to_string(),
                "qty": r.qty.normalize().to_string(),
            })
        })
        .collect::<Vec<_>>()
        .into();
    result["cancelled"] = out
        .cancelled
        .iter()
        .map(|(line, qty)| {
            serde_json::json!({
                "sales_line_id": line.to_string(),
                "qty": qty.normalize().to_string(),
            })
        })
        .collect::<Vec<_>>()
        .into();
    result
}

/// `sales.order.cancel` — a draft, or a confirmed order the customer holds
/// nothing of; reservations are released. `invoice:draft`.
pub async fn cancel_order(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SalesOrderCancelSpec,
) -> Result<Execution, SalesError> {
    require(ctx, capability::INVOICE_DRAFT)?;
    let env = envelope(
        ctx,
        OP_ORDER_CANCEL,
        idempotency_key,
        serde_json::json!({
            "sales_order_id": spec.sales_order_id.to_string(),
            "expected_version": spec.expected_version,
            "reason": spec.reason,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::cancel(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SalesError::into_command)?;
            Ok(uow::succeeded(
                end_result(&out),
                vec![order_id_of(&out.order)],
                vec![order_effect(&out.order)],
            ))
        })
    })
    .await
    .map_err(SalesError::from)
}

/// `sales.order.close` — close a part-delivered or delivered order short: the
/// outstanding quantity is cancelled and reservations are released.
/// `invoice:draft`.
pub async fn close_order(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SalesOrderCloseSpec,
) -> Result<Execution, SalesError> {
    require(ctx, capability::INVOICE_DRAFT)?;
    let env = envelope(
        ctx,
        OP_ORDER_CLOSE,
        idempotency_key,
        serde_json::json!({
            "sales_order_id": spec.sales_order_id.to_string(),
            "expected_version": spec.expected_version,
            "reason": spec.reason,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = orders::close(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SalesError::into_command)?;
            Ok(uow::succeeded(
                end_result(&out),
                vec![order_id_of(&out.order)],
                vec![order_effect(&out.order)],
            ))
        })
    })
    .await
    .map_err(SalesError::from)
}
