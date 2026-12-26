//! The C02 issue-path hook point. `issue_document` calls this after
//! `mark_issued` for receivable-side posting kinds so the open item (or
//! the credit-note settlement source) materializes in the same
//! transaction as the issue journal — one atomic issuance (FIN-005).
//!
//! The controller wires the call (see
//! `docs/finance-os/proposals/C03/registration.md`); until then the
//! standalone `receivables.open_item.materialize` command converges the
//! identical rows, and this entry is what the tests exercise for the
//! wired path.

use std::collections::HashSet;

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::types::{DocumentHeader, DocumentKind, VoidSpec};
use crate::finance::settlements::payments as settlement_payments;
use crate::finance::settlements::types::SettlementSide;

use super::allocations;
use super::error::ReceivableError;
use super::lifecycle;
use super::materialize::{self, MaterializeOutcome};
use super::rows;
use super::types::{
    AllocationKind, CloseKind, CloseSpec, OpenItemLifecycle, ReverseSpec, SettlementKind,
    SettlementLifecycle,
};

/// Call inside `issue_document` (after `mark_issued`) when
/// `header.kind.side() == Receivable && header.kind.posts()`:
/// INVOICE → open item; CREDIT_NOTE → settlement source. Non-AR kinds
/// are ignored so the call site can stay unconditional per kind.
pub async fn on_document_issued(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
) -> Result<MaterializeOutcome, ReceivableError> {
    materialize::materialize_header(tx, ctx, inv, header).await
}

/// Whether the issued kind produces a receivable-side derived row —
/// the controller's call-site predicate.
pub fn materializes(kind: DocumentKind) -> bool {
    matches!(kind, DocumentKind::Invoice | DocumentKind::CreditNote)
}

/// Call inside `void_document` after `mark_void` when `materializes`
/// holds — the receivable footprint collapses in the same transaction
/// as the void journal so nothing voided stays collectible:
///
/// * INVOICE — every standing allocation reverses first (a consumed
///   receipt/credit frees back to residual, payments un-mark), then
///   the restored residual absorbs through the VOID_ABSORB close path
///   and the item terminalizes `CLOSED|VOIDED`. An item whose money
///   already moved another way (WRITTEN_OFF, manually CLOSED) refuses
///   the void — the operator reverses that leg explicitly first.
/// * CREDIT_NOTE — the same cascade over the allocations the credit
///   consumed (its open items reopen — the debt the credit settled
///   exists again), then the settlement terminalizes `REVERSED`.
///
/// Replays converge: a replayed void sees the item already
/// `CLOSED|VOIDED` (or the settlement already `REVERSED`) and no-ops.
pub async fn on_document_voided(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
    spec: &VoidSpec,
) -> Result<(), ReceivableError> {
    match header.kind {
        DocumentKind::Invoice => void_invoice(tx, ctx, inv, header, spec).await,
        DocumentKind::CreditNote => void_credit_note(tx, ctx, inv, header, spec).await,
        _ => Ok(()),
    }
}

/// APPLY rows on this event spine that no REVERSAL has consumed yet.
fn standing_allocations(events: &[super::types::AllocationEvent]) -> Vec<Uuid> {
    let reversed: HashSet<Uuid> = events
        .iter()
        .filter_map(|e| e.reverses_allocation_id)
        .collect();
    events
        .iter()
        .filter(|e| e.kind == AllocationKind::Apply && !reversed.contains(&e.allocation_id))
        .map(|e| e.allocation_id)
        .collect()
}

async fn void_invoice(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
    spec: &VoidSpec,
) -> Result<(), ReceivableError> {
    let entity_id = ctx.entity_id();
    let Some(item) = rows::get_open_item_by_header(tx, &entity_id, &header.header_id).await? else {
        // Zero-gross invoices never materialize — nothing to collapse.
        return Ok(());
    };
    match item.lifecycle {
        OpenItemLifecycle::Closed if item.close_kind == Some(CloseKind::Voided) => {
            return Ok(());
        }
        OpenItemLifecycle::Closed | OpenItemLifecycle::WrittenOff => {
            // Money already moved another way (write-off journal,
            // manual close): unwinding it is the operator's explicit
            // reversal command, never a silent side effect of void.
            return Err(ReceivableError::forbidden(format!(
                "void_requires_unwind:{}",
                item.lifecycle.as_str()
            )));
        }
        OpenItemLifecycle::Open | OpenItemLifecycle::Settled => {}
    }

    // Free the money the document was holding before absorbing the
    // residual — a consumed receipt's residual returns (unapplied
    // cash), a consumed credit's residual returns to its settlement.
    let events = rows::list_allocations_for_item(tx, &item.open_item_id).await?;
    for allocation_id in standing_allocations(&events) {
        let outcome = allocations::reverse_with_document(
            tx,
            ctx,
            inv,
            &ReverseSpec {
                allocation_id,
                book_id: item.book_id,
                accounting_date: spec.accounting_date,
            },
        )
        .await?;
        // HC10-E: a reversed allocation on a payment-backed settlement
        // must also post the advance↔control reverse reclass — without
        // it the freed residual returns to customer advance on the
        // subledger while GL never sees cash leave AR control. The
        // helper no-ops on document-backed settlements (credit notes),
        // so mixed-source allocations stay correct.
        settlement_payments::reclass_reverse_for_settlement(
            tx,
            inv,
            SettlementSide::Ar,
            &outcome.allocation_id,
            &outcome.settlement_id,
            outcome.amount,
            &outcome.settlement_residual,
            &item.book_id,
            &spec.accounting_date,
        )
        .await
        .map_err(|e| ReceivableError::dependency(format!("{}:{}", e.code(), e.reason())))?;
    }

    // close() reads the header fresh — VOID + void_journal_id are
    // already committed inside this transaction, so the residual
    // absorbs through VOID_ABSORB and the item terminalizes.
    lifecycle::close(
        tx,
        ctx,
        inv,
        &CloseSpec {
            open_item_id: item.open_item_id,
            reason: spec.reason.clone(),
        },
    )
    .await?;
    Ok(())
}

async fn void_credit_note(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
    spec: &VoidSpec,
) -> Result<(), ReceivableError> {
    let entity_id = ctx.entity_id();
    let source_ref = header.header_id.to_string();
    let Some(settlement) =
        rows::get_settlement_by_ref(tx, &entity_id, SettlementKind::CreditNote, &source_ref)
            .await?
    else {
        // Zero-gross credits never materialize — nothing to collapse.
        return Ok(());
    };
    if settlement.lifecycle == SettlementLifecycle::Reversed {
        return Ok(());
    }
    let book_id = settlement
        .book_id
        .ok_or_else(|| ReceivableError::dependency("credit_book_missing"))?;

    // Every item the credit settled owes again — each reversal appends
    // its own event and restores both residuals.
    let events = rows::list_allocations_for_settlement(tx, &settlement.settlement_id).await?;
    for allocation_id in standing_allocations(&events) {
        allocations::reverse(
            tx,
            ctx,
            inv,
            &ReverseSpec {
                allocation_id,
                book_id,
                accounting_date: spec.accounting_date,
            },
        )
        .await?;
    }

    // Whole source cancelled — the residual is gone with the document,
    // so it can never release through new allocations.
    let settlement = rows::get_settlement_for_update(tx, &entity_id, &settlement.settlement_id)
        .await?
        .ok_or_else(|| ReceivableError::dependency("credit_settlement_missing"))?;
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
