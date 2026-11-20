//! The command surface of `finance::sales`: every write is a typed command
//! through `uow::execute` (receipt, effects and audit in the same transaction).
//! The order commands declare no `posting` scope: a sales order commits nothing
//! to the ledger. Stock leaves and cost of goods sold posts through the
//! delivery commands, which declare the posting scope of the order's book and
//! the delivery date.
//!
//! Capability mapping: create, update, confirm, cancel, close and invoice need
//! `invoice:draft`; recording a delivery or a return needs `journal:post`, as
//! the inventory issue it is built on does. Reads are in `api::v2::suite::reads`
//! (`sales/list_orders`, `sales/get_order`, `sales/list_deliveries`,
//! `sales/get_delivery`).

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{roles::capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, PostingScope};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

use super::deliveries;
use super::error::SalesError;
use super::invoicing;
use super::orders;
use super::types::*;

pub const OP_ORDER_CREATE: &str = "sales.order.create";
pub const OP_ORDER_UPDATE: &str = "sales.order.update";
pub const OP_ORDER_CONFIRM: &str = "sales.order.confirm";
pub const OP_ORDER_CANCEL: &str = "sales.order.cancel";
pub const OP_ORDER_CLOSE: &str = "sales.order.close";
pub const OP_ORDER_INVOICE: &str = "sales.order.invoice";
pub const OP_DELIVERY_RECORD: &str = "sales.delivery.record";
pub const OP_DELIVERY_RETURN: &str = "sales.delivery.return";

const EFFECT_ORDER: &str = "SALES_ORDER";
const EFFECT_DELIVERY: &str = "SALES_DELIVERY";
const EFFECT_MOVEMENT: &str = "INV_MOVEMENT";
const EFFECT_DOCUMENT: &str = "COMMERCIAL_DOCUMENT";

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

// ---------------------------------------------------------------------------
// deliveries and invoicing
// ---------------------------------------------------------------------------

pub fn delivery_json(d: &Delivery) -> serde_json::Value {
    serde_json::json!({
        "delivery_id": d.delivery_id.to_string(),
        "source_kind": d.source_kind,
        "sales_order_id": opt_u(d.sales_order_id),
        "header_id": opt_u(d.header_id),
        "doc_kind": d.doc_kind.as_str(),
        "returns_delivery_id": opt_u(d.returns_delivery_id),
        "delivery_ref": d.delivery_ref,
        "delivery_date": d.delivery_date.to_db_string(),
        "warehouse_id": d.warehouse_id.to_string(),
        "book_id": d.book_id.to_string(),
        "source_document_id": opt_u(d.source_document_id),
    })
}

pub fn delivery_line_json(l: &DeliveryLine) -> serde_json::Value {
    serde_json::json!({
        "delivery_line_id": l.delivery_line_id.to_string(),
        "seq": l.seq,
        "sales_line_id": opt_u(l.sales_line_id),
        "document_line_id": opt_u(l.document_line_id),
        "inv_item_id": opt_u(l.inv_item_id),
        "location_id": opt_u(l.location_id),
        "qty": l.qty.normalize().to_string(),
        "base_qty": l.base_qty.map(|q| q.normalize().to_string()),
        "value": l.value.as_ref().map(money),
        "movement_id": opt_u(l.movement_id),
        "journal_id": opt_u(l.journal_id),
        "returns_delivery_line_id": opt_u(l.returns_delivery_line_id),
    })
}

/// The journals a delivery posted, as the commands report them.
pub fn journals_json(journals: &[(Uuid, String)]) -> Vec<serde_json::Value> {
    journals
        .iter()
        .map(|(id, number)| {
            serde_json::json!({
                "journal_id": id.to_string(),
                "journal_number": number,
            })
        })
        .collect()
}

fn delivery_result(out: &deliveries::DeliveryOutcome) -> serde_json::Value {
    serde_json::json!({
        "delivery": delivery_json(&out.delivery),
        "lines": out.lines.iter().map(delivery_line_json).collect::<Vec<_>>(),
        "order": out.order.as_ref().map(order_json),
        "order_lines": out.order_lines.iter().map(line_json).collect::<Vec<_>>(),
        "journals": journals_json(&out.journals),
        "released": out.released.iter().map(Uuid::to_string).collect::<Vec<_>>(),
        "deduplicated": out.deduplicated,
    })
}

/// The business ids and effects a delivery or return records: the delivery, its
/// order when it has one, and each stock movement.
pub fn delivery_effects(out: &deliveries::DeliveryOutcome) -> (Vec<BusinessId>, Vec<NewEffect>) {
    let book = Some(out.delivery.book_id);
    let mut bids = vec![BusinessId {
        kind: EFFECT_DELIVERY.to_string(),
        id: out.delivery.delivery_id.to_string(),
    }];
    let mut effects = vec![NewEffect {
        effect_kind: EFFECT_DELIVERY.to_string(),
        effect_key: "delivery:0".into(),
        target_book_id: book,
        target: Some(out.delivery.delivery_id.to_string()),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref: Some(out.delivery.delivery_id.to_string()),
    }];
    if let Some(order) = &out.order {
        bids.push(order_id_of(order));
        effects.push(order_effect(order));
    }
    for movement in out.lines.iter().filter_map(|l| l.movement_id) {
        bids.push(BusinessId {
            kind: EFFECT_MOVEMENT.to_string(),
            id: movement.to_string(),
        });
        effects.push(NewEffect {
            effect_kind: EFFECT_MOVEMENT.to_string(),
            effect_key: format!("movement:{movement}"),
            target_book_id: book,
            target: Some(movement.to_string()),
            request_digest: None,
            outcome: OutcomeKind::Succeeded,
            result_ref: Some(movement.to_string()),
        });
    }
    (bids, effects)
}

/// `sales.delivery.record` — deliver part or all of an order's outstanding
/// quantity: stock leaves at cost, cost of goods sold posts, the reservation is
/// consumed and the order's counters and lifecycle advance, in one transaction.
/// `journal:post`, with the posting scope of the order's book and the delivery
/// date.
pub async fn record_delivery(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DeliveryRecordSpec,
) -> Result<Execution, SalesError> {
    require(ctx, capability::JOURNAL_POST)?;
    let mut env = envelope(
        ctx,
        OP_DELIVERY_RECORD,
        idempotency_key,
        serde_json::json!({
            "sales_order_id": spec.sales_order_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "delivery_ref": spec.delivery_ref,
            "delivery_date": spec.delivery_date.to_db_string(),
            "warehouse_id": spec.warehouse_id.to_string(),
            "release_reservations": spec.release_reservations,
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "sales_line_id": l.sales_line_id.to_string(),
                "qty": l.qty.to_string(),
                "location_id": opt_u(l.location_id),
            })).collect::<Vec<_>>(),
        }),
    );
    env.posting = Some(PostingScope {
        accounting_date: spec.delivery_date,
        book_ids: vec![spec.book_id],
    });
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = deliveries::record(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SalesError::into_command)?;
            let (bids, effects) = delivery_effects(&out);
            Ok(uow::succeeded(delivery_result(&out), bids, effects))
        })
    })
    .await
    .map_err(SalesError::from)
}

/// `sales.delivery.return` — take part or all of a delivery back at the value
/// it left with. `journal:post`, with the posting scope of the order's book and
/// the return date.
pub async fn return_delivery(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: DeliveryReturnSpec,
) -> Result<Execution, SalesError> {
    require(ctx, capability::JOURNAL_POST)?;
    let mut env = envelope(
        ctx,
        OP_DELIVERY_RETURN,
        idempotency_key,
        serde_json::json!({
            "delivery_id": spec.delivery_id.to_string(),
            "book_id": spec.book_id.to_string(),
            "delivery_ref": spec.delivery_ref,
            "return_date": spec.return_date.to_db_string(),
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "delivery_line_id": l.delivery_line_id.to_string(),
                "qty": l.qty.to_string(),
            })).collect::<Vec<_>>(),
        }),
    );
    env.posting = Some(PostingScope {
        accounting_date: spec.return_date,
        book_ids: vec![spec.book_id],
    });
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = deliveries::return_goods(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SalesError::into_command)?;
            let (bids, effects) = delivery_effects(&out);
            Ok(uow::succeeded(delivery_result(&out), bids, effects))
        })
    })
    .await
    .map_err(SalesError::from)
}

/// `sales.order.invoice` — draft one invoice for everything delivered and not
/// yet invoiced, through the existing draft path. `invoice:draft`.
pub async fn invoice_order(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: InvoiceFromOrderSpec,
) -> Result<Execution, SalesError> {
    require(ctx, capability::INVOICE_DRAFT)?;
    let env = envelope(
        ctx,
        OP_ORDER_INVOICE,
        idempotency_key,
        serde_json::json!({
            "sales_order_id": spec.sales_order_id.to_string(),
            "series_id": opt_u(spec.series_id),
            "payment_terms_id": opt_u(spec.payment_terms_id),
            "due_date": spec.due_date.map(|d| d.to_db_string()),
            "memo": spec.memo,
        }),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = invoicing::invoice_order(tx, &inv.context, &inv, &spec)
                .await
                .map_err(SalesError::into_command)?;
            Ok(uow::succeeded(
                serde_json::json!({
                    "header_id": out.header_id.to_string(),
                    "lines": out.billed.iter().map(|(line, qty)| serde_json::json!({
                        "sales_line_id": line.to_string(),
                        "qty": qty.normalize().to_string(),
                    })).collect::<Vec<_>>(),
                    "order": order_json(&out.order),
                    "deduplicated": out.deduplicated,
                }),
                vec![
                    order_id_of(&out.order),
                    BusinessId {
                        kind: EFFECT_DOCUMENT.to_string(),
                        id: out.header_id.to_string(),
                    },
                ],
                vec![
                    order_effect(&out.order),
                    NewEffect {
                        effect_kind: EFFECT_DOCUMENT.to_string(),
                        effect_key: "document:0".into(),
                        target_book_id: Some(out.order.book_id),
                        target: Some(out.header_id.to_string()),
                        request_digest: None,
                        outcome: OutcomeKind::Succeeded,
                        result_ref: Some(out.header_id.to_string()),
                    },
                ],
            ))
        })
    })
    .await
    .map_err(SalesError::from)
}
