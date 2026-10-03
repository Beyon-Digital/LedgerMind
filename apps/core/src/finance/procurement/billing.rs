//! Billing hooks — the commitment-side stage moves that downstream
//! lanes drive (`mark_billed` is the O04 matching entry point,
//! `mark_paid` is C05's settlement entry point).
//!
//! `mark_billed(po, invoice_ref, [(po_line, billed_qty)])`: covers
//! net-received quantities by bill — `accrued → invoiced` at the
//! commitment basis (`qty × PO unit price`; real bill amounts and price
//! variances are the matching lane's). Idempotent per
//! (`invoice_ref`, `po_line`) — a repeated call with the same ref and
//! same quantities dedupes; the same ref with different quantities is
//! an `IDEMPOTENCY_CONFLICT`.
//!
//! `mark_paid(po, settlement_ref, [(po_line, paid_amount)])` — the
//! settlement-side hook: `invoiced → paid` per line, bounded by
//! `billed_value − paid_value` so paid can never exceed billed.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{CurrencyCode, Quantity, UnitPrice};

use super::budget;
use super::digest;
use super::error::ProcurementError;
use super::receipts::outstanding_value;
use super::rows;
use super::types::*;

// ---------------------------------------------------------------------------
// mark_billed — the O04 matching hook
// ---------------------------------------------------------------------------

pub struct MarkBilledOutcome {
    pub po: PurchaseOrder,
    /// Line ids whose stage move deduped onto an existing event.
    pub deduplicated_lines: Vec<Uuid>,
}

/// `procurement.po.mark_billed` — record billed quantities against a
/// PO (the matching lane calls this when a bill binds to PO lines).
/// `bill:post`.
pub async fn mark_billed(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &MarkBilledSpec,
) -> Result<MarkBilledOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    if spec.lines.is_empty() {
        return Err(ProcurementError::forbidden("lines_required"));
    }
    let invoice_ref = spec.invoice_ref.trim();
    if invoice_ref.is_empty() || invoice_ref.len() > 127 {
        return Err(ProcurementError::forbidden("invoice_ref_invalid"));
    }
    let po = rows::get_po_for_update(tx, &entity_id, &spec.po_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", spec.po_id))?;
    if !matches!(
        po.lifecycle,
        PoLifecycle::PartiallyReceived | PoLifecycle::Received
    ) {
        return Err(ProcurementError::forbidden(format!(
            "billing_requires_received:{}",
            po.lifecycle.as_str()
        )));
    }
    let po_lines = rows::list_po_lines_for_update(tx, &po.po_id).await?;
    let currency = CurrencyCode::parse(&po.currency)
        .map_err(|_| ProcurementError::dependency("currency_decode"))?;

    let mut deduped = Vec::new();
    for l in &spec.lines {
        let po_line = po_lines
            .iter()
            .find(|p| p.po_line_id == l.po_line_id)
            .ok_or_else(|| ProcurementError::not_found("proc_po_lines", l.po_line_id))?;
        if l.billed_qty <= Decimal::ZERO {
            return Err(ProcurementError::forbidden("billed_qty_nonpositive"));
        }
        // The link identity is checked first: a resubmitted
        // (invoice_ref, po_line) must dedupe or conflict even when the
        // headroom check would otherwise deny — replay semantics are
        // decided by identity, never by residual.
        if let Some(existing) =
            rows::get_link_ref(tx, &entity_id, &l.po_line_id, "INVOICE", invoice_ref).await?
        {
            if existing.qty == l.billed_qty {
                deduped.push(l.po_line_id);
                continue;
            }
            return Err(ProcurementError::idempotency_conflict(
                "proc_link_refs",
                format!("{invoice_ref}:{}", l.po_line_id),
            ));
        }
        // Only net-received, un-billed quantities may bill — returned or
        // un-received goods never reach a bill.
        let billable = po_line.net_received() - po_line.billed_qty;
        if l.billed_qty > billable {
            return Err(ProcurementError::insufficient_residual(format!(
                "billable_exceeded:{}:{}",
                billable, l.billed_qty
            )));
        }
        let price = UnitPrice::new(po_line.unit_price, currency).map_err(ProcurementError::from)?;
        let qty = Quantity::new(l.billed_qty).map_err(ProcurementError::from)?;
        let value = price
            .extended(&qty)
            .map_err(ProcurementError::from)?
            .amount
            .amount();
        if let Some(budget_id) = po.budget_id {
            budget::invoice(
                tx,
                &entity_id,
                &budget_id,
                value,
                &po.currency,
                invoice_ref,
                &l.po_line_id,
                &inv.command_id,
            )
            .await?;
        }
        rows::insert_link_ref(
            tx,
            &entity_id,
            &po.po_id,
            &l.po_line_id,
            "INVOICE",
            invoice_ref,
            l.billed_qty,
            value,
            &inv.command_id,
        )
        .await?;
        rows::apply_po_line_counters(
            tx,
            &l.po_line_id,
            Decimal::ZERO,
            Decimal::ZERO,
            l.billed_qty,
            value,
            Decimal::ZERO,
            Decimal::ZERO,
            None,
            None,
            None,
        )
        .await?;
    }

    // Recompute PO billing axis + committed mirror.
    let lines_now = rows::list_po_lines(tx, &po.po_id).await?;
    let all_billed = lines_now.iter().all(|l| l.billed_qty >= l.net_received());
    let any_billed = lines_now.iter().any(|l| !l.billed_qty.is_zero());
    let billing_state = if all_billed {
        BillingState::Full
    } else if any_billed {
        BillingState::Partial
    } else {
        BillingState::None
    };
    let committed_after = outstanding_value(&lines_now)?;
    let all_resolved = lines_now.iter().all(|l| l.outstanding().is_zero());
    let (new_lifecycle, close_cmd) = if billing_state == BillingState::Full && all_resolved {
        (PoLifecycle::Closed, Some(inv.command_id))
    } else {
        (po.lifecycle, None)
    };

    let seq = po.event_seq + 1;
    rows::insert_po_event(
        tx,
        &entity_id,
        &po.po_id,
        seq,
        PoEventKind::Billed,
        &serde_json::json!({
            "invoice_ref": invoice_ref,
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "po_line_id": l.po_line_id.to_string(),
                "billed_qty": l.billed_qty.to_string(),
            })).collect::<Vec<_>>(),
            "billing_state": billing_state.as_str(),
        }),
        &inv.command_id,
        &digest::po_event_identity(&inv.command_id, "billed"),
    )
    .await?;
    let po = rows::update_po(
        tx,
        &po,
        new_lifecycle,
        billing_state,
        committed_after,
        po.approval_id,
        po.request_nonce,
        close_cmd,
        seq,
    )
    .await?;
    Ok(MarkBilledOutcome {
        po,
        deduplicated_lines: deduped,
    })
}

// ---------------------------------------------------------------------------
// mark_paid — the C05 settlement hook
// ---------------------------------------------------------------------------

pub struct MarkPaidOutcome {
    pub po: PurchaseOrder,
    pub deduplicated_lines: Vec<Uuid>,
}

/// `procurement.po.mark_paid` — record paid amounts against billed
/// value (the settlements lane calls this when a payment covers the
/// bill). `payment:record`.
pub async fn mark_paid(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &MarkPaidSpec,
) -> Result<MarkPaidOutcome, ProcurementError> {
    let entity_id = ctx.entity_id();
    if spec.lines.is_empty() {
        return Err(ProcurementError::forbidden("lines_required"));
    }
    let settlement_ref = spec.settlement_ref.trim();
    if settlement_ref.is_empty() || settlement_ref.len() > 127 {
        return Err(ProcurementError::forbidden("settlement_ref_invalid"));
    }
    let po = rows::get_po_for_update(tx, &entity_id, &spec.po_id)
        .await?
        .ok_or_else(|| ProcurementError::not_found("proc_purchase_orders", spec.po_id))?;
    if !matches!(
        po.lifecycle,
        PoLifecycle::PartiallyReceived | PoLifecycle::Received | PoLifecycle::Closed
    ) {
        return Err(ProcurementError::forbidden(format!(
            "paying_requires_billed:{}",
            po.lifecycle.as_str()
        )));
    }
    let po_lines = rows::list_po_lines_for_update(tx, &po.po_id).await?;

    let mut deduped = Vec::new();
    for l in &spec.lines {
        let po_line = po_lines
            .iter()
            .find(|p| p.po_line_id == l.po_line_id)
            .ok_or_else(|| ProcurementError::not_found("proc_po_lines", l.po_line_id))?;
        if l.paid_amount <= Decimal::ZERO {
            return Err(ProcurementError::forbidden("paid_amount_nonpositive"));
        }
        // Same ordering rule as mark_billed: the link identity decides
        // replay semantics before the residual bound denies.
        if let Some(existing) =
            rows::get_link_ref(tx, &entity_id, &l.po_line_id, "SETTLEMENT", settlement_ref).await?
        {
            if existing.amount == l.paid_amount {
                deduped.push(l.po_line_id);
                continue;
            }
            return Err(ProcurementError::idempotency_conflict(
                "proc_link_refs",
                format!("{settlement_ref}:{}", l.po_line_id),
            ));
        }
        let payable = po_line.billed_value - po_line.paid_value;
        if l.paid_amount > payable {
            return Err(ProcurementError::insufficient_residual(format!(
                "paid_exceeds_billed:{}:{}",
                payable, l.paid_amount
            )));
        }
        if let Some(budget_id) = po.budget_id {
            budget::pay(
                tx,
                &entity_id,
                &budget_id,
                l.paid_amount,
                &po.currency,
                settlement_ref,
                &l.po_line_id,
                &inv.command_id,
            )
            .await?;
        }
        rows::insert_link_ref(
            tx,
            &entity_id,
            &po.po_id,
            &l.po_line_id,
            "SETTLEMENT",
            settlement_ref,
            Decimal::ONE, // qty unused for settlements — carries 1
            l.paid_amount,
            &inv.command_id,
        )
        .await?;
        rows::apply_po_line_counters(
            tx,
            &l.po_line_id,
            Decimal::ZERO,
            Decimal::ZERO,
            Decimal::ZERO,
            Decimal::ZERO,
            l.paid_amount,
            Decimal::ZERO,
            None,
            None,
            None,
        )
        .await?;
    }

    let seq = po.event_seq + 1;
    rows::insert_po_event(
        tx,
        &entity_id,
        &po.po_id,
        seq,
        PoEventKind::Paid,
        &serde_json::json!({
            "settlement_ref": settlement_ref,
            "lines": spec.lines.iter().map(|l| serde_json::json!({
                "po_line_id": l.po_line_id.to_string(),
                "paid_amount": crate::render::format_money(&l.paid_amount),
            })).collect::<Vec<_>>(),
        }),
        &inv.command_id,
        &digest::po_event_identity(&inv.command_id, "paid"),
    )
    .await?;
    let committed_after = outstanding_value(&rows::list_po_lines(tx, &po.po_id).await?)?;
    let po = rows::update_po(
        tx,
        &po,
        po.lifecycle,
        po.billing_state,
        committed_after,
        po.approval_id,
        po.request_nonce,
        None,
        seq,
    )
    .await?;
    Ok(MarkPaidOutcome {
        po,
        deduplicated_lines: deduped,
    })
}
