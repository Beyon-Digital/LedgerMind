//! The payables side of tax withheld on a bill (`india-tax-depth` requirements
//! 8.4, 8.5 and 8.8): a `WITHHOLDING` settlement for exactly the withheld
//! amount, allocated to the bill's open item, so what is left to pay the
//! supplier is the bill less the tax.
//!
//! The allocation is not a payment and the generic reverse refuses it: the tax
//! authority is owed the amount for as long as the bill stands. Voiding the bill
//! ([`release`]) is the only way to undo it.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::AccountingDate;
use crate::finance::workflow::workitem;
use crate::render::format_money;

use super::digest;
use super::error::PayableError;
use super::rows;
use super::types::*;

fn source_ref(header_id: &Uuid) -> String {
    format!("withholding:{header_id}")
}

/// Settle `amount` of the bill's open item with the tax its leg (`journal_id`)
/// posted. Returns the settlement's id. The item was materialized by the same
/// transaction, so it is open, unheld and unallocated.
pub async fn apply(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header_id: &Uuid,
    amount: &Decimal,
    journal_id: Uuid,
    accounting_date: &AccountingDate,
) -> Result<Uuid, PayableError> {
    let entity_id = ctx.entity_id();
    let found = rows::get_open_item_by_header(tx, &entity_id, header_id)
        .await?
        .ok_or_else(|| PayableError::dependency("withholding_open_item_missing"))?;
    let item = rows::get_open_item_for_update(tx, &entity_id, &found.open_item_id)
        .await?
        .ok_or_else(|| PayableError::dependency("withholding_open_item_missing"))?;
    if *amount > item.open_amount {
        return Err(PayableError::insufficient_residual(format!(
            "item_residual:{}:{}",
            item.open_item_id, item.open_amount
        )));
    }
    let source_ref = source_ref(header_id);
    let settlement = SettlementSource {
        settlement_id: digest::settlement_identity(
            &entity_id,
            SettlementKind::Withholding.as_str(),
            &source_ref,
        ),
        entity_id,
        kind: SettlementKind::Withholding,
        source_ref,
        party_id: item.party_id,
        book_id: Some(item.book_id),
        currency: item.currency.clone(),
        declared_total: *amount,
        allocated_total: Decimal::ZERO,
        residual: *amount,
        accounting_date: *accounting_date,
        journal_id: Some(journal_id),
        beneficiary_id: None,
        beneficiary_revision: None,
        lifecycle: SettlementLifecycle::Open,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    let settlement = rows::insert_settlement(tx, &settlement)
        .await?
        .ok_or_else(|| PayableError::dependency("withholding_settlement_conflict"))?;

    let allocation_id = digest::allocation_identity(&inv.command_id, "withholding");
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
        &item.open_item_id,
        &settlement.settlement_id,
        alloc_seq,
        AllocationKind::Apply,
        amount,
        &item.currency,
        accounting_date,
        None,
        Some(journal_id),
        None,
        &inv.command_id,
        &allocation_id,
    )
    .await?;
    rows::insert_item_event(
        tx,
        &entity_id,
        &item.open_item_id,
        seq,
        ItemEventKind::Allocated,
        &serde_json::json!({
            "allocation_id": allocation_id.to_string(),
            "settlement_id": settlement.settlement_id.to_string(),
            "settlement_kind": settlement.kind.as_str(),
            "amount": format_money(amount),
            "open_amount": format_money(&open),
            "lifecycle": lifecycle.as_str(),
        }),
        Some(allocation_id),
        &inv.command_id,
        &digest::item_event_identity(&inv.command_id, "withheld"),
    )
    .await?;
    rows::update_open_item(
        tx,
        &item,
        &allocated,
        &open,
        lifecycle,
        seq,
        item.hold_state,
        item.hold_reason.as_deref(),
        item.hold_work_item_id,
        settled.then(chrono::Utc::now),
        item.closed_command_id,
        item.close_kind,
    )
    .await?;
    rows::update_settlement_balances(
        tx,
        &settlement,
        amount,
        &Decimal::ZERO,
        SettlementLifecycle::Exhausted,
        None,
    )
    .await?;
    Ok(settlement.settlement_id)
}

/// Give the withheld amount back to the open item of a bill being voided, and
/// end the settlement. The caller mirrors the journal leg. The item's residual
/// is the bill's again, which the existing close then absorbs.
pub async fn release(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    settlement_id: &Uuid,
    void_journal_id: Uuid,
    accounting_date: &AccountingDate,
) -> Result<(), PayableError> {
    let entity_id = ctx.entity_id();
    let settlement = rows::get_settlement_for_update(tx, &entity_id, settlement_id)
        .await?
        .filter(|s| s.kind == SettlementKind::Withholding)
        .ok_or_else(|| PayableError::not_found("ap_settlement_sources", *settlement_id))?;
    if settlement.lifecycle == SettlementLifecycle::Reversed {
        return Err(PayableError::forbidden("settlement_reversed"));
    }
    let allocation = rows::list_allocations_for_settlement(tx, settlement_id)
        .await?
        .into_iter()
        .find(|a| a.kind == AllocationKind::Apply)
        .ok_or_else(|| PayableError::dependency("withholding_allocation_missing"))?;
    let item = rows::get_open_item_for_update(tx, &entity_id, &allocation.open_item_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_open_items", allocation.open_item_id))?;
    if item.lifecycle == OpenItemLifecycle::Closed {
        return Err(PayableError::forbidden("payable_already_closed"));
    }

    let reversal_id = digest::allocation_identity(&inv.command_id, "withholding-release");
    let alloc_seq = item.event_seq + 1;
    let seq = alloc_seq + 1;
    let allocated = item.allocated_total - allocation.amount;
    let open = item.original_amount - allocated;
    rows::insert_allocation(
        tx,
        &entity_id,
        &item.open_item_id,
        settlement_id,
        alloc_seq,
        AllocationKind::Reversal,
        &allocation.amount,
        &allocation.currency,
        accounting_date,
        None,
        Some(void_journal_id),
        Some(allocation.allocation_id),
        &inv.command_id,
        &reversal_id,
    )
    .await?;
    rows::insert_item_event(
        tx,
        &entity_id,
        &item.open_item_id,
        seq,
        ItemEventKind::Unallocated,
        &serde_json::json!({
            "allocation_id": allocation.allocation_id.to_string(),
            "reversal_id": reversal_id.to_string(),
            "settlement_kind": settlement.kind.as_str(),
            "amount": format_money(&allocation.amount),
            "open_amount": format_money(&open),
        }),
        Some(reversal_id),
        &inv.command_id,
        &digest::item_event_identity(&inv.command_id, "withheld-released"),
    )
    .await?;
    rows::update_open_item(
        tx,
        &item,
        &allocated,
        &open,
        OpenItemLifecycle::Open,
        seq,
        item.hold_state,
        item.hold_reason.as_deref(),
        item.hold_work_item_id,
        None,
        None,
        None,
    )
    .await?;
    // A held item that was settled raises its task again, as any reversal does.
    if item.hold_state == HoldState::OnHold && item.lifecycle != OpenItemLifecycle::Open {
        workitem::create(
            tx,
            ctx,
            &super::lifecycle::hold_workitem(&item, item.row_version + 1, None),
        )
        .await
        .map_err(PayableError::from)?;
    }
    // An exhausted source reopens before it ends: the table allows no other way.
    let reopened = rows::update_settlement_balances(
        tx,
        &settlement,
        &Decimal::ZERO,
        &settlement.declared_total,
        SettlementLifecycle::Open,
        None,
    )
    .await?;
    rows::update_settlement_balances(
        tx,
        &reopened,
        &Decimal::ZERO,
        &reopened.declared_total,
        SettlementLifecycle::Reversed,
        None,
    )
    .await?;
    Ok(())
}
