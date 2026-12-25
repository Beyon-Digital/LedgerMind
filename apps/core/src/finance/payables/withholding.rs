//! The payables side of income tax withheld on a supplier (`india-tax-depth`
//! requirements 8.4, 8.5, 8.8 and 9.2): `WITHHOLDING` settlement sources, and
//! their allocations to bills, so what is left to pay a supplier is the bill
//! less the tax.
//!
//! A source is the tax one bill withheld ([`apply`]), used at once and in full,
//! or the tax withheld on an advance ([`declare`]), which later bills use up
//! ([`settle`]). The allocation is not a payment and the generic reverse
//! refuses it: the tax authority is owed the amount for as long as the bill
//! stands. Voiding the bill or reversing the advance ([`release`]) are the only
//! ways to undo it.

use std::collections::HashSet;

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

/// The facts of a new withholding source.
pub struct Declared<'a> {
    /// Names the source within the entity, for example `withholding:<bill>`.
    pub source_ref: String,
    pub party_id: Uuid,
    pub book_id: Uuid,
    pub currency: &'a str,
    pub amount: Decimal,
    /// The leg that posted the tax.
    pub journal_id: Uuid,
    pub accounting_date: AccountingDate,
}

/// Record tax withheld on a supplier, not yet used against any bill.
pub async fn declare(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    declared: Declared<'_>,
) -> Result<SettlementSource, PayableError> {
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
        beneficiary_id: None,
        beneficiary_revision: None,
        lifecycle: SettlementLifecycle::Open,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    rows::insert_settlement(tx, &settlement)
        .await?
        .ok_or_else(|| PayableError::dependency("withholding_settlement_conflict"))
}

/// Settle `amount` of a bill's open item from a withholding source. `slot`
/// tells apart the allocations one command makes.
#[allow(clippy::too_many_arguments)]
pub async fn settle(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    settlement: &SettlementSource,
    header_id: &Uuid,
    amount: &Decimal,
    journal_id: Uuid,
    accounting_date: &AccountingDate,
    slot: &str,
) -> Result<(), PayableError> {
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
    if *amount > settlement.residual {
        return Err(PayableError::insufficient_residual(format!(
            "settlement_residual:{}:{}",
            settlement.settlement_id, settlement.residual
        )));
    }
    let allocation_id = digest::allocation_identity(&inv.command_id, slot);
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
        &digest::item_event_identity(&inv.command_id, &format!("withheld:{slot}")),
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
    let used = settlement.allocated_total + amount;
    let residual = settlement.declared_total - used;
    rows::update_settlement_balances(
        tx,
        settlement,
        &used,
        &residual,
        if residual.is_zero() {
            SettlementLifecycle::Exhausted
        } else {
            SettlementLifecycle::Open
        },
        None,
    )
    .await?;
    Ok(())
}

/// Settle a bill that has just issued with the tax its own leg posted. Returns
/// the source's id.
pub async fn apply(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header_id: &Uuid,
    declared: Declared<'_>,
) -> Result<Uuid, PayableError> {
    let (amount, journal_id, date) = (
        declared.amount,
        declared.journal_id,
        declared.accounting_date,
    );
    let settlement = declare(tx, ctx, inv, declared).await?;
    settle(
        tx,
        ctx,
        inv,
        &settlement,
        header_id,
        &amount,
        journal_id,
        &date,
        "withholding",
    )
    .await?;
    Ok(settlement.settlement_id)
}

/// Give back what a source settled: on one bill (`header_id`), or on every one.
/// The caller mirrors the journal legs. Each item owes the amount again; a
/// voided bill's item is then absorbed by the existing close. `end` closes the
/// source for good, as a voided bill's own tax and a reversed advance need.
#[allow(clippy::too_many_arguments)]
pub async fn release(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    settlement_id: &Uuid,
    header_id: Option<&Uuid>,
    void_journal_id: Uuid,
    accounting_date: &AccountingDate,
    end: bool,
) -> Result<(), PayableError> {
    let entity_id = ctx.entity_id();
    let settlement = rows::get_settlement_for_update(tx, &entity_id, settlement_id)
        .await?
        .filter(|s| s.kind == SettlementKind::Withholding)
        .ok_or_else(|| PayableError::not_found("ap_settlement_sources", *settlement_id))?;
    if settlement.lifecycle == SettlementLifecycle::Reversed {
        return Err(PayableError::forbidden("settlement_reversed"));
    }
    let events = rows::list_allocations_for_settlement(tx, settlement_id).await?;
    let reversed: HashSet<Uuid> = events
        .iter()
        .filter_map(|e| e.reverses_allocation_id)
        .collect();
    let mut released = Decimal::ZERO;
    for allocation in events
        .iter()
        .filter(|e| e.kind == AllocationKind::Apply && !reversed.contains(&e.allocation_id))
    {
        let item = rows::get_open_item_for_update(tx, &entity_id, &allocation.open_item_id)
            .await?
            .ok_or_else(|| PayableError::not_found("ap_open_items", allocation.open_item_id))?;
        if header_id.is_some_and(|h| *h != item.origin_header_id) {
            continue;
        }
        if item.lifecycle == OpenItemLifecycle::Closed {
            return Err(PayableError::forbidden("payable_already_closed"));
        }
        let reversal_id = digest::allocation_identity(
            &inv.command_id,
            &format!("withholding-release:{}", allocation.allocation_id),
        );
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
            &digest::item_event_identity(
                &inv.command_id,
                &format!("withheld-released:{}", allocation.allocation_id),
            ),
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
        // A held item that was settled raises its task again, as any reversal
        // does.
        if item.hold_state == HoldState::OnHold && item.lifecycle != OpenItemLifecycle::Open {
            workitem::create(
                tx,
                ctx,
                &super::lifecycle::hold_workitem(&item, item.row_version + 1, None),
            )
            .await
            .map_err(PayableError::from)?;
        }
        released += allocation.amount;
    }
    // An exhausted source reopens before it ends: the table allows no other way.
    let used = settlement.allocated_total - released;
    let reopened = rows::update_settlement_balances(
        tx,
        &settlement,
        &used,
        &(settlement.declared_total - used),
        SettlementLifecycle::Open,
        None,
    )
    .await?;
    if end {
        if !used.is_zero() {
            return Err(PayableError::forbidden("withholding_still_used"));
        }
        rows::update_settlement_balances(
            tx,
            &reopened,
            &Decimal::ZERO,
            &reopened.declared_total,
            SettlementLifecycle::Reversed,
            None,
        )
        .await?;
    }
    Ok(())
}
