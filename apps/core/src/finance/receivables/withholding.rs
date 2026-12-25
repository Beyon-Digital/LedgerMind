//! The receivables side of income tax a customer withheld (`india-tax-depth`
//! requirements 9.3, 9.5 and 9.6): a `WITHHOLDING` settlement source for the
//! withheld amount, allocated to the invoices the receipt paid, so a customer
//! that paid net of tax owes nothing more.
//!
//! The generic reverse refuses the allocation. It ends with the receipt
//! ([`release`]), or is freed when the invoice is voided.

use std::collections::HashSet;

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::AccountingDate;
use crate::finance::workflow::workitem;
use crate::render::format_money;

use super::allocations::{self, WORKITEM_SOURCE_KIND};
use super::digest;
use super::error::ReceivableError;
use super::rows;
use super::types::*;

/// What a customer withheld with one receipt.
pub struct Declared<'a> {
    pub source_ref: String,
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub currency: &'a str,
    pub amount: Decimal,
    pub journal_id: Uuid,
    pub accounting_date: AccountingDate,
}

/// Record the withheld amount and settle the given open items with it, each up
/// to what it still owes, in id order. More than they owe together is refused.
/// Returns the source's id.
pub async fn apply(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    declared: Declared<'_>,
    open_items: &[Uuid],
) -> Result<Uuid, ReceivableError> {
    let entity_id = ctx.entity_id();
    let settlement = SettlementSource {
        settlement_id: digest::settlement_identity(
            &entity_id,
            SettlementKind::Withholding.as_str(),
            &declared.source_ref,
        ),
        entity_id,
        kind: SettlementKind::Withholding,
        source_ref: declared.source_ref,
        party_id: declared.party_id,
        book_id: Some(declared.book_id),
        currency: declared.currency.to_string(),
        declared_total: declared.amount,
        allocated_total: Decimal::ZERO,
        residual: declared.amount,
        accounting_date: declared.accounting_date,
        journal_id: Some(declared.journal_id),
        lifecycle: SettlementLifecycle::Open,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    let settlement = rows::insert_settlement(tx, &settlement)
        .await?
        .ok_or_else(|| ReceivableError::dependency("withholding_settlement_conflict"))?;

    let mut ids = open_items.to_vec();
    ids.sort();
    ids.dedup();
    let mut left = declared.amount;
    for open_item_id in ids {
        if left.is_zero() {
            break;
        }
        let item = rows::get_open_item_for_update(tx, &entity_id, &open_item_id)
            .await?
            .ok_or_else(|| ReceivableError::not_found("ar_open_items", open_item_id))?;
        let amount = left.min(item.open_amount);
        if amount.is_zero() {
            continue;
        }
        left -= amount;
        let slot = format!("withholding:{open_item_id}");
        let allocation_id = digest::allocation_identity(&inv.command_id, &slot);
        let alloc_seq = item.event_seq + 1;
        let seq = alloc_seq + 1;
        let allocated = item.allocated_total + amount;
        let open = item.original_amount - allocated;
        let settled = open.is_zero();
        let lifecycle = if settled {
            OpenItemLifecycle::Settled
        } else {
            OpenItemLifecycle::Open
        };
        rows::insert_allocation(
            tx,
            &entity_id,
            &open_item_id,
            &settlement.settlement_id,
            alloc_seq,
            AllocationKind::Apply,
            &amount,
            &item.currency,
            &declared.accounting_date,
            None,
            Some(declared.journal_id),
            None,
            &inv.command_id,
            &allocation_id,
        )
        .await?;
        rows::insert_item_event(
            tx,
            &entity_id,
            &open_item_id,
            seq,
            ItemEventKind::Allocated,
            &serde_json::json!({
                "allocation_id": allocation_id.to_string(),
                "settlement_id": settlement.settlement_id.to_string(),
                "settlement_kind": settlement.kind.as_str(),
                "amount": format_money(&amount),
                "open_amount": format_money(&open),
                "lifecycle": lifecycle.as_str(),
            }),
            Some(allocation_id),
            &inv.command_id,
            &digest::item_event_identity(&inv.command_id, &slot),
        )
        .await?;
        rows::update_open_item(
            tx,
            &item,
            &allocated,
            &open,
            lifecycle,
            seq,
            item.dispute_state,
            item.dispute_reason.as_deref(),
            item.dispute_work_item_id,
            item.promised_date,
            item.promise_note.as_deref(),
            settled.then(chrono::Utc::now),
            item.closed_command_id,
            item.close_kind,
        )
        .await?;
        if settled {
            workitem::resolve_source_items(
                tx,
                WORKITEM_SOURCE_KIND,
                &open_item_id.to_string(),
                "settled",
                inv.command_id,
            )
            .await
            .map_err(ReceivableError::from)?;
        }
    }
    if !left.is_zero() {
        return Err(ReceivableError::forbidden("withheld_exceeds_outstanding"));
    }
    rows::update_settlement_balances(
        tx,
        &settlement,
        &declared.amount,
        &Decimal::ZERO,
        SettlementLifecycle::Exhausted,
        None,
    )
    .await?;
    Ok(settlement.settlement_id)
}

/// Undo what a receipt's withheld amount settled and end the source: the
/// receipt it came with is being reversed.
pub async fn release(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    settlement_id: &Uuid,
    book_id: Uuid,
    accounting_date: &AccountingDate,
) -> Result<(), ReceivableError> {
    let entity_id = ctx.entity_id();
    let events = rows::list_allocations_for_settlement(tx, settlement_id).await?;
    let reversed: HashSet<Uuid> = events
        .iter()
        .filter_map(|e| e.reverses_allocation_id)
        .collect();
    for allocation in events
        .iter()
        .filter(|e| e.kind == AllocationKind::Apply && !reversed.contains(&e.allocation_id))
    {
        allocations::reverse_with_document(
            tx,
            ctx,
            inv,
            &ReverseSpec {
                allocation_id: allocation.allocation_id,
                book_id,
                accounting_date: *accounting_date,
            },
        )
        .await?;
    }
    let settlement = rows::get_settlement_for_update(tx, &entity_id, settlement_id)
        .await?
        .ok_or_else(|| ReceivableError::not_found("ar_settlement_sources", *settlement_id))?;
    rows::update_settlement_balances(
        tx,
        &settlement,
        &settlement.allocated_total,
        &settlement.residual,
        SettlementLifecycle::Reversed,
        None,
    )
    .await?;
    Ok(())
}
