//! Drafting an invoice from a sales order.
//!
//! `sales.order.invoice` bills what was delivered and not yet invoiced: for
//! each order line, delivered less returned less the quantity already on live
//! invoices, where live means a `DRAFT` or an `ISSUED` invoice line carrying
//! the order line's reference (`sales-line:<id>`). The invoiced quantity is
//! derived, never stored, so a discarded draft makes its quantity invoiceable
//! again and a voided invoice never counted. The draft goes through the
//! existing draft path (`commercial.document.draft`) once, one line per order
//! line with something to bill, at the order's price, discount and tax code.
//!
//! Issuing the invoice is a separate step, and the document lane refuses it
//! (`invoice_exceeds_delivered:<line>`) if the invoice would bill more than was
//! delivered.
//!
//! Lock order: the order header and then its lines, so two drafts for one order
//! queue and the second sees the first's lines.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::types::{
    DocumentKind, DraftLineSpec, DraftSpec, HeaderTaxIntent, LineTaxIntent,
};
use crate::finance::commercial::documents::{digest as doc_digest, drafts, rows as doc_rows};

use super::digest;
use super::error::SalesError;
use super::orders;
use super::rows;
use super::types::*;

/// The most characters of a memo a draft carries.
const MAX_MEMO: usize = 1024;

/// What `sales.order.invoice` wrote.
pub struct InvoiceOutcome {
    pub order: SalesOrder,
    /// The draft invoice.
    pub header_id: Uuid,
    /// Per order line billed, the quantity on the draft, in line order.
    pub billed: Vec<(Uuid, Decimal)>,
    /// `true` when the same command had already drafted this invoice.
    pub deduplicated: bool,
}

/// The quantity of a line that can still be invoiced: held by the customer
/// (delivered less returned) less what live invoices already bill. Never
/// negative.
pub fn uninvoiced(line: &SalesLine, invoiced: Decimal) -> Decimal {
    (line.net_delivered() - invoiced).max(Decimal::ZERO)
}

/// `sales.order.invoice` — draft one invoice for everything delivered and not
/// yet invoiced.
pub async fn invoice_order(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &InvoiceFromOrderSpec,
) -> Result<InvoiceOutcome, SalesError> {
    let entity_id = ctx.entity_id();
    let memo = orders::trimmed(&spec.memo, MAX_MEMO, "memo")?;
    let order = orders::locked_order(tx, &entity_id, &spec.sales_order_id).await?;
    if order.lifecycle == OrderLifecycle::Draft {
        return Err(SalesError::forbidden(format!(
            "order_not_invoiceable:{}",
            order.lifecycle.as_str()
        )));
    }

    // A command that finds its own draft returns it.
    let header_id = doc_digest::document_identity(
        &entity_id,
        DocumentKind::Invoice.as_str(),
        &inv.envelope.idempotency_key,
    );
    if doc_rows::get_header(tx, &entity_id, &header_id)
        .await?
        .is_some()
    {
        return Ok(InvoiceOutcome {
            order,
            header_id,
            billed: Vec::new(),
            deduplicated: true,
        });
    }

    let lines = rows::list_lines_for_update(tx, &order.sales_order_id).await?;
    let ids: Vec<Uuid> = lines.iter().map(|l| l.sales_line_id).collect();
    let invoiced = rows::invoiced_quantities(tx, &entity_id, &ids).await?;
    let mut billed: Vec<(Uuid, Decimal)> = Vec::new();
    let mut draft_lines: Vec<DraftLineSpec> = Vec::new();
    for line in &lines {
        let qty = uninvoiced(
            line,
            invoiced
                .get(&line.sales_line_id)
                .copied()
                .unwrap_or(Decimal::ZERO),
        );
        if qty.is_zero() {
            continue;
        }
        billed.push((line.sales_line_id, qty));
        draft_lines.push(DraftLineSpec {
            catalog_item_id: line.catalog_item_id,
            description: line.description.clone(),
            quantity: qty.normalize().to_string(),
            unit_price: line.unit_price.normalize().to_string(),
            uom_code: line.uom_code.clone(),
            discount_percent: Some(line.discount_percent.normalize().to_string()),
            tax_code: line.tax_code.clone(),
            tax_mode: None,
            account_id: None,
            dimension_set_id: None,
            source_line_ref: Some(rows::sales_line_ref(&line.sales_line_id)),
            // The invoice follows the books: each line's tax is determined from
            // its item and the party, as on any other draft.
            tax: LineTaxIntent::default(),
        });
    }
    if draft_lines.is_empty() {
        return Err(SalesError::forbidden("nothing_to_invoice"));
    }

    let number = order
        .order_number
        .clone()
        .ok_or_else(|| SalesError::dependency("order_number_missing"))?;
    let header = drafts::create_draft(
        tx,
        ctx,
        inv,
        &DraftSpec {
            kind: DocumentKind::Invoice,
            party_id: order.party_id,
            book_id: order.book_id,
            series_id: spec.series_id,
            currency: order.currency.clone(),
            payment_terms_id: spec.payment_terms_id,
            due_date: spec.due_date,
            original_header_id: None,
            independent_credit_reason: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            memo: memo.unwrap_or_else(|| format!("Sales order {number}")),
            source_channel: "API".to_string(),
            lines: draft_lines,
            tax: HeaderTaxIntent::default(),
        },
    )
    .await?;

    let event_seq = order.event_seq + 1;
    let order = rows::update_order_state(
        tx,
        &order.sales_order_id,
        order.lifecycle,
        event_seq,
        rows::StateStamps::default(),
    )
    .await?;
    rows::insert_event(
        tx,
        &entity_id,
        &order.sales_order_id,
        event_seq,
        OrderEventKind::Invoiced,
        &serde_json::json!({
            "header_id": header.header_id.to_string(),
            "lines": billed.iter().map(|(line, qty)| serde_json::json!({
                "sales_line_id": line.to_string(),
                "qty": qty.normalize().to_string(),
            })).collect::<Vec<_>>(),
        }),
        &inv.command_id,
        &digest::event_identity(&inv.command_id, "invoiced"),
    )
    .await?;
    Ok(InvoiceOutcome {
        order,
        header_id: header.header_id,
        billed,
        deduplicated: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(ordered: &str, delivered: &str, returned: &str) -> SalesLine {
        SalesLine {
            sales_line_id: Uuid::from_u128(1),
            entity_id: Uuid::from_u128(2),
            sales_order_id: Uuid::from_u128(3),
            seq: 1,
            catalog_item_id: None,
            inv_item_id: None,
            description: "x".into(),
            uom_code: None,
            ordered_qty: ordered.parse().unwrap(),
            base_qty_per_uom: None,
            unit_price: Decimal::ONE,
            discount_percent: Decimal::ZERO,
            tax_code: None,
            extended_amount: Decimal::ONE,
            delivered_qty: delivered.parse().unwrap(),
            returned_qty: returned.parse().unwrap(),
            cancelled_qty: Decimal::ZERO,
            reservation_id: None,
            row_version: 1,
        }
    }

    #[test]
    fn what_can_be_invoiced_is_held_less_invoiced_and_never_negative() {
        let l = line("10", "6", "2");
        assert_eq!(uninvoiced(&l, Decimal::ZERO), "4".parse().unwrap());
        assert_eq!(uninvoiced(&l, "3".parse().unwrap()), "1".parse().unwrap());
        // Invoiced before a return: nothing more to bill, not a negative.
        assert_eq!(uninvoiced(&l, "6".parse().unwrap()), Decimal::ZERO);
    }
}
