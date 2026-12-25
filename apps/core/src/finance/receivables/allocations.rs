//! The allocation engine (§11.3): typed APPLY/REVERSAL events between a
//! settlement source and open items. Settlement and item rows lock `FOR
//! UPDATE` in stable order (settlement first, then items sorted by id);
//! residual arithmetic runs under those locks so concurrent allocations
//! linearize — a loser sees `INSUFFICIENT_RESIDUAL` and rolls back
//! cleanly (no partial state). The derived figures (`allocated_total`,
//! `open_amount`, `residual`) are the only columns money moves through —
//! CHECK constraints keep them arithmetically tied to the events.
//!
//! Receipt-kind applies materialize the document-level settlement fact
//! in `commercial_document_payments` (the allocation lane owns that
//! table per its schema comment); credit notes and write-offs leave it
//! alone — their journals already posted at issue/write-off time.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::posting as doc_posting;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::{DocumentKind, DocumentStatus};
use crate::finance::workflow::workitem;

use super::digest;
use super::error::ReceivableError;
use super::rows;
use super::types::*;

/// The WorkItem `source_kind` the receivables lane registers — the typed
/// pointer `resolve_source_items` clears on settlement/closure.
pub const WORKITEM_SOURCE_KIND: &str = "ar_open_items";

/// One applied allocation inside an apply command.
#[derive(Debug, Clone)]
pub struct AppliedAllocation {
    pub open_item_id: Uuid,
    pub allocation_id: Uuid,
    pub amount: Decimal,
    pub open_amount: Decimal,
    pub lifecycle: OpenItemLifecycle,
}

pub struct ApplyOutcome {
    pub settlement_id: Uuid,
    pub settlement_created: bool,
    pub allocations: Vec<AppliedAllocation>,
    pub residual: Decimal,
    pub exhausted: bool,
}

pub struct ReverseOutcome {
    pub allocation_id: Uuid,
    pub reversal_id: Uuid,
    pub open_item_id: Uuid,
    pub settlement_id: Uuid,
    pub amount: Decimal,
    pub item_open_amount: Decimal,
    pub item_lifecycle: OpenItemLifecycle,
    pub settlement_residual: Decimal,
    pub reversal_journal_id: Option<Uuid>,
}

/// Take the settlement row under `FOR UPDATE`, creating it lazily when
/// the spec names a not-yet-materialized source (a credit note issued
/// through C02 but never materialized, or a first-use receipt).
async fn resolve_settlement(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SettlementSourceSpec,
) -> Result<(SettlementSource, bool), ReceivableError> {
    let entity_id = ctx.entity_id();
    match spec {
        SettlementSourceSpec::Receipt {
            source_ref,
            declared_total,
            accounting_date,
        } => {
            let existing = rows::get_settlement_by_ref_for_update(
                tx,
                &entity_id,
                SettlementKind::Receipt,
                source_ref,
            )
            .await?;
            if let Some(s) = existing {
                // A receipt identity is bound to its declared arrival —
                // a second declaration with different material conflicts.
                if &s.declared_total != declared_total {
                    return Err(ReceivableError::idempotency_conflict(
                        "ar_settlement_sources",
                        format!("{source_ref}:declared_total"),
                    ));
                }
                if s.accounting_date != *accounting_date {
                    return Err(ReceivableError::idempotency_conflict(
                        "ar_settlement_sources",
                        format!("{source_ref}:accounting_date"),
                    ));
                }
                return Ok((s, false));
            }
            Ok((build_settlement(spec, ctx, inv)?, true))
        }
        SettlementSourceSpec::CreditNote { credit_header_id } => {
            let source_ref = credit_header_id.to_string();
            // The header lock serializes apply against `void_document`:
            // a credit whose issue journal was reversed can never back
            // new allocations, whether or not its settlement row already
            // exists.
            let header = doc_rows::get_header_for_update(tx, &entity_id, credit_header_id)
                .await?
                .ok_or_else(|| {
                    ReceivableError::not_found("commercial_headers_v2", credit_header_id)
                })?;
            if header.status != DocumentStatus::Issued {
                return Err(ReceivableError::forbidden(format!(
                    "credit_not_issued:{}",
                    header.status.as_str()
                )));
            }
            if header.kind != DocumentKind::CreditNote {
                return Err(ReceivableError::forbidden(format!(
                    "not_a_credit_note:{}",
                    header.kind.as_str()
                )));
            }
            let existing = rows::get_settlement_by_ref_for_update(
                tx,
                &entity_id,
                SettlementKind::CreditNote,
                &source_ref,
            )
            .await?;
            if let Some(s) = existing {
                return Ok((s, false));
            }
            // Lazy materialization: the credit note may have issued
            // before its materialize command ran — converge here.
            let s = SettlementSource {
                settlement_id: digest::settlement_identity(
                    &entity_id,
                    SettlementKind::CreditNote.as_str(),
                    &source_ref,
                ),
                entity_id,
                kind: SettlementKind::CreditNote,
                source_ref,
                party_id: header
                    .party_id
                    .ok_or_else(|| ReceivableError::dependency("credit_party_missing"))?,
                book_id: header.book_id,
                currency: header.currency.clone(),
                declared_total: header.gross_total,
                allocated_total: Decimal::ZERO,
                residual: header.gross_total,
                accounting_date: header
                    .accounting_date
                    .ok_or_else(|| ReceivableError::dependency("credit_posting_date_missing"))?,
                journal_id: header.journal_id,
                lifecycle: SettlementLifecycle::Open,
                created_command_id: inv.command_id,
                created_at: None,
                row_version: 1,
            };
            Ok((s, true))
        }
    }
}

fn build_settlement(
    spec: &SettlementSourceSpec,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
) -> Result<SettlementSource, ReceivableError> {
    let entity_id = ctx.entity_id();
    match spec {
        SettlementSourceSpec::Receipt {
            source_ref,
            declared_total,
            accounting_date,
        } => {
            if source_ref.trim().is_empty() || source_ref.len() > 127 {
                return Err(ReceivableError::forbidden("receipt_ref_invalid"));
            }
            if *declared_total <= Decimal::ZERO {
                return Err(ReceivableError::forbidden("receipt_amount_not_positive"));
            }
            Ok(SettlementSource {
                settlement_id: digest::settlement_identity(
                    &entity_id,
                    SettlementKind::Receipt.as_str(),
                    source_ref,
                ),
                entity_id,
                kind: SettlementKind::Receipt,
                source_ref: source_ref.clone(),
                // Party resolves from the first target inside apply —
                // stamped on creation there.
                party_id: Uuid::nil(),
                book_id: None,
                currency: String::new(),
                declared_total: *declared_total,
                allocated_total: Decimal::ZERO,
                residual: *declared_total,
                accounting_date: *accounting_date,
                journal_id: None,
                lifecycle: SettlementLifecycle::Open,
                created_command_id: inv.command_id,
                created_at: None,
                row_version: 1,
            })
        }
        SettlementSourceSpec::CreditNote { .. } => {
            unreachable!("credit notes resolve through their header")
        }
    }
}

/// `receivables.allocation.apply` handler.
pub async fn apply(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ApplySpec,
) -> Result<ApplyOutcome, ReceivableError> {
    let entity_id = ctx.entity_id();
    if spec.targets.is_empty() {
        return Err(ReceivableError::forbidden("targets_required"));
    }

    // Settlement first (stable lock order), then targets sorted by id.
    let (mut settlement, mut settlement_created) =
        resolve_settlement(tx, ctx, inv, &spec.source).await?;
    if settlement.lifecycle == SettlementLifecycle::Reversed {
        return Err(ReceivableError::forbidden("settlement_reversed"));
    }

    let mut sorted_targets = spec.targets.clone();
    sorted_targets.sort_by_key(|t| t.open_item_id);
    for w in sorted_targets.windows(2) {
        if w[0].open_item_id == w[1].open_item_id {
            return Err(ReceivableError::forbidden("duplicate_target"));
        }
    }

    if settlement_created {
        // Receipt identity carries no party/currency — they derive from
        // the first target and bind forever after. The read is unlocked:
        // those fields freeze at materialization, and taking the item
        // lock here would invert the settlement → items lock order (a
        // concurrent locker of an existing settlement would deadlock
        // against us).
        if settlement.kind == SettlementKind::Receipt {
            let first = rows::get_open_item(tx, &entity_id, &sorted_targets[0].open_item_id)
                .await?
                .ok_or_else(|| {
                    ReceivableError::not_found("ar_open_items", sorted_targets[0].open_item_id)
                })?;
            settlement.party_id = first.party_id;
            settlement.currency = first.currency.clone();
            settlement.book_id = Some(first.book_id);
        }
        // Insert blocks on a concurrent in-flight insert of the same
        // natural key until that transaction commits — the re-select
        // then locks and converges onto the winner's row.
        settlement = match rows::insert_settlement(tx, &settlement).await? {
            Some(s) => s,
            None => {
                let won = rows::get_settlement_by_ref_for_update(
                    tx,
                    &entity_id,
                    settlement.kind,
                    &settlement.source_ref,
                )
                .await?
                .ok_or_else(|| ReceivableError::dependency("settlement_disappeared"))?;
                // Concurrent declaration with different material is a
                // real conflict, not a race.
                if won.declared_total != settlement.declared_total
                    || won.accounting_date != settlement.accounting_date
                    || won.currency != settlement.currency
                {
                    return Err(ReceivableError::idempotency_conflict(
                        "ar_settlement_sources",
                        settlement.source_ref,
                    ));
                }
                won
            }
        };
        // Only the insert's winner created the row.
        settlement_created = settlement.created_command_id == inv.command_id;
    }

    let mut items: Vec<OpenItem> = Vec::with_capacity(sorted_targets.len());
    for target in &sorted_targets {
        let item = rows::get_open_item_for_update(tx, &entity_id, &target.open_item_id)
            .await?
            .ok_or_else(|| ReceivableError::not_found("ar_open_items", target.open_item_id))?;
        items.push(item);
    }

    // Whole-batch validation before any write — a denied apply leaves
    // nothing behind.
    let mut running_residual = settlement.residual;
    for (target, item) in sorted_targets.iter().zip(items.iter()) {
        if target.amount <= Decimal::ZERO {
            return Err(ReceivableError::forbidden("amount_not_positive"));
        }
        if item.lifecycle != OpenItemLifecycle::Open {
            return Err(ReceivableError::forbidden(format!(
                "item_not_open:{}",
                item.lifecycle.as_str()
            )));
        }
        if item.currency != settlement.currency {
            return Err(ReceivableError::forbidden(format!(
                "currency_mismatch:{}:{}",
                settlement.currency, item.currency
            )));
        }
        if item.party_id != settlement.party_id {
            return Err(ReceivableError::forbidden(format!(
                "party_mismatch:{}",
                target.open_item_id
            )));
        }
        // A bound settlement can only clear receivables in its own book
        // — the credit's AR-control leg already posted there, and a
        // receipt binds to the book of its first target.
        if let Some(book) = settlement.book_id {
            if book != item.book_id {
                return Err(ReceivableError::forbidden(format!(
                    "book_mismatch:{}",
                    target.open_item_id
                )));
            }
        }
        if target.amount > item.open_amount {
            return Err(ReceivableError::insufficient_residual(format!(
                "item_residual:{}:{}",
                target.open_item_id, item.open_amount
            )));
        }
        if target.amount > running_residual {
            return Err(ReceivableError::insufficient_residual(format!(
                "settlement_residual:{}:{}",
                settlement.settlement_id, running_residual
            )));
        }
        running_residual -= target.amount;
    }

    // Write path — all events derive their identities from this command.
    let mut applied = Vec::with_capacity(sorted_targets.len());
    let mut total = Decimal::ZERO;
    for (i, (target, item)) in sorted_targets.iter().zip(items.iter()).enumerate() {
        let allocation_id = digest::allocation_identity(&inv.command_id, &format!("apply:{i}"));
        let mut seq = item.event_seq + 1;
        let alloc_seq = seq;
        seq += 1; // the ALLOCATED item event takes the next ordinal
        let new_allocated = item.allocated_total + target.amount;
        let new_open = item.original_amount - new_allocated;
        let new_lifecycle = if new_open == Decimal::ZERO {
            OpenItemLifecycle::Settled
        } else {
            OpenItemLifecycle::Open
        };
        let settled_at = if new_lifecycle == OpenItemLifecycle::Settled {
            Some(chrono::Utc::now())
        } else {
            item.settled_at
        };

        let payment_id = if settlement.kind == SettlementKind::Receipt {
            // settlement_ref is VARCHAR(63) + unique per entity — the
            // receipt ref prefixes (≤26 chars, readable) and the
            // allocation id disambiguates repeated part-applies of the
            // same receipt to the same item.
            let settlement_ref = format!(
                "{}#{}",
                settlement.source_ref.chars().take(26).collect::<String>(),
                allocation_id
            );
            Some(
                rows::insert_document_payment(
                    tx,
                    &entity_id,
                    &item.origin_header_id,
                    &target.amount,
                    &item.currency,
                    &settlement.accounting_date,
                    &settlement_ref,
                    &inv.command_id,
                    &allocation_id,
                )
                .await?,
            )
        } else {
            None
        };

        rows::insert_allocation(
            tx,
            &entity_id,
            &item.open_item_id,
            &settlement.settlement_id,
            alloc_seq,
            AllocationKind::Apply,
            &target.amount,
            &item.currency,
            &settlement.accounting_date,
            payment_id,
            settlement.journal_id,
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
                "amount": crate::render::format_money(&target.amount),
                "open_amount": crate::render::format_money(&new_open),
                "lifecycle": new_lifecycle.as_str(),
            }),
            Some(allocation_id),
            &inv.command_id,
            &digest::item_event_identity(&inv.command_id, &format!("allocated:{i}")),
        )
        .await?;

        rows::update_open_item(
            tx,
            item,
            &new_allocated,
            &new_open,
            new_lifecycle,
            seq,
            item.dispute_state,
            item.dispute_reason.as_deref(),
            item.dispute_work_item_id,
            item.promised_date,
            item.promise_note.as_deref(),
            settled_at,
            item.closed_command_id,
            item.close_kind,
        )
        .await?;

        // Settling resolves the item's open collection WorkItems in the
        // same commit (source-authoritative resolution, §8.3).
        if new_lifecycle == OpenItemLifecycle::Settled {
            workitem::resolve_source_items(
                tx,
                WORKITEM_SOURCE_KIND,
                &item.open_item_id.to_string(),
                "settled",
                inv.command_id,
            )
            .await
            .map_err(ReceivableError::from)?;
        }

        total += target.amount;
        applied.push(AppliedAllocation {
            open_item_id: item.open_item_id,
            allocation_id,
            amount: target.amount,
            open_amount: new_open,
            lifecycle: new_lifecycle,
        });
    }

    let new_settlement_allocated = settlement.allocated_total + total;
    let new_residual = settlement.declared_total - new_settlement_allocated;
    let new_settlement_lifecycle = if new_residual == Decimal::ZERO {
        SettlementLifecycle::Exhausted
    } else {
        SettlementLifecycle::Open
    };
    rows::update_settlement_balances(
        tx,
        &settlement,
        &new_settlement_allocated,
        &new_residual,
        new_settlement_lifecycle,
        None,
    )
    .await?;

    Ok(ApplyOutcome {
        settlement_id: settlement.settlement_id,
        settlement_created,
        allocations: applied,
        residual: new_residual,
        exhausted: new_settlement_lifecycle == SettlementLifecycle::Exhausted,
    })
}

/// `receivables.allocation.reverse` handler — appends the REVERSAL
/// event and restores both residuals. Write-off reversals commit the
/// mirrored write-off journal in the same transaction. Tax a customer withheld
/// is not reversed on its own: it goes with its receipt or its invoice.
pub async fn reverse(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReverseSpec,
) -> Result<ReverseOutcome, ReceivableError> {
    let entity_id = ctx.entity_id();
    if let Some(allocation) = rows::get_allocation(tx, &entity_id, &spec.allocation_id).await? {
        let source = rows::get_settlement(tx, &entity_id, &allocation.settlement_id).await?;
        if source.is_some_and(|s| s.kind == SettlementKind::Withholding) {
            return Err(ReceivableError::forbidden("withholding_irreversible"));
        }
    }
    reverse_with_document(tx, ctx, inv, spec).await
}

/// [`reverse`] for a caller that is undoing the document or the receipt the
/// allocation belongs to, so tax withheld with it is undone too.
pub(crate) async fn reverse_with_document(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReverseSpec,
) -> Result<ReverseOutcome, ReceivableError> {
    let entity_id = ctx.entity_id();
    let allocation = rows::get_allocation(tx, &entity_id, &spec.allocation_id)
        .await?
        .ok_or_else(|| ReceivableError::not_found("ar_allocation_events", spec.allocation_id))?;
    if allocation.kind != AllocationKind::Apply {
        return Err(ReceivableError::forbidden("reversal_targets_apply_only"));
    }
    if rows::get_reversal_of(tx, &allocation.allocation_id)
        .await?
        .is_some()
    {
        return Err(ReceivableError::forbidden("allocation_already_reversed"));
    }

    // Lock order: settlement, then the item.
    let settlement = rows::get_settlement_for_update(tx, &entity_id, &allocation.settlement_id)
        .await?
        .ok_or_else(|| {
            ReceivableError::not_found("ar_settlement_sources", allocation.settlement_id)
        })?;
    let item = rows::get_open_item_for_update(tx, &entity_id, &allocation.open_item_id)
        .await?
        .ok_or_else(|| ReceivableError::not_found("ar_open_items", allocation.open_item_id))?;

    if settlement.kind == SettlementKind::VoidAbsorb {
        return Err(ReceivableError::forbidden("void_absorb_irreversible"));
    }
    if settlement.lifecycle == SettlementLifecycle::Reversed {
        return Err(ReceivableError::forbidden("settlement_reversed"));
    }
    if item.book_id != spec.book_id {
        return Err(ReceivableError::forbidden("book_mismatch"));
    }
    if item.close_kind == Some(CloseKind::Voided) {
        return Err(ReceivableError::forbidden("voided_item_terminal"));
    }

    // Reversing a write-off posts the mirror of its journal.
    let reversal_journal = if settlement.kind == SettlementKind::WriteOff {
        let journal_id = settlement
            .journal_id
            .ok_or_else(|| ReceivableError::dependency("writeoff_journal_missing"))?;
        let mirror = doc_posting::load_journal_mirror(tx, &journal_id)
            .await
            .map_err(ReceivableError::from)?;
        if mirror.is_empty() {
            return Err(ReceivableError::dependency(format!(
                "writeoff_journal_lines_missing:{journal_id}"
            )));
        }
        let description = format!(
            "Reversal of write-off on open item {} (allocation {})",
            item.open_item_id, allocation.allocation_id
        );
        let (jid, _num) = doc_posting::commit_journal(
            tx,
            inv,
            item.book_id,
            &spec.accounting_date,
            &description,
            mirror,
            &format!("writeoff-reversal-journal:{}", allocation.allocation_id),
        )
        .await
        .map_err(ReceivableError::from)?;
        Some(jid)
    } else {
        None
    };

    // The reversal identity derives from the target allocation, not a
    // fixed slot: document voids reverse every standing allocation under
    // one command, and a fixed `reverse:0` slot would PK-collide on the
    // second reversal and roll the whole void back.
    let reversal_id = digest::allocation_identity(
        &inv.command_id,
        &format!("reverse:{}", allocation.allocation_id),
    );
    let mut seq = item.event_seq + 1;
    let alloc_seq = seq;
    seq += 1;

    rows::insert_allocation(
        tx,
        &entity_id,
        &item.open_item_id,
        &settlement.settlement_id,
        alloc_seq,
        AllocationKind::Reversal,
        &allocation.amount,
        &allocation.currency,
        &spec.accounting_date,
        None,
        reversal_journal,
        Some(allocation.allocation_id),
        &inv.command_id,
        &reversal_id,
    )
    .await?;

    if let Some(payment_id) = allocation.payment_id {
        rows::mark_document_payment_reversed(tx, &payment_id).await?;
    }

    let new_allocated = item.allocated_total - allocation.amount;
    let new_open = item.original_amount - new_allocated;
    rows::insert_item_event(
        tx,
        &entity_id,
        &item.open_item_id,
        seq,
        ItemEventKind::Unallocated,
        &serde_json::json!({
            "allocation_id": allocation.allocation_id.to_string(),
            "reversal_id": reversal_id.to_string(),
            "amount": crate::render::format_money(&allocation.amount),
            "open_amount": crate::render::format_money(&new_open),
        }),
        Some(reversal_id),
        &inv.command_id,
        &digest::item_event_identity(
            &inv.command_id,
            &format!("unallocated:{}", allocation.allocation_id),
        ),
    )
    .await?;

    // A reopened item still flagged disputed needs its collections task
    // back — the settle that resolved the old WorkItem is gone, so a
    // fresh task raises under the item's new row version carrying the
    // reopened balance, and the item points at the replacement task.
    let new_dispute_work_item_id = if item.dispute_state == DisputeState::Disputed {
        let mut reopened = item.clone();
        reopened.open_amount = new_open;
        reopened.lifecycle = OpenItemLifecycle::Open;
        let (wi, _deduped) = workitem::create(
            tx,
            ctx,
            &super::lifecycle::dispute_workitem(&reopened, item.row_version + 1, None),
        )
        .await
        .map_err(ReceivableError::from)?;
        Some(wi.work_item_id)
    } else {
        item.dispute_work_item_id
    };

    rows::update_open_item(
        tx,
        &item,
        &new_allocated,
        &new_open,
        OpenItemLifecycle::Open,
        seq,
        item.dispute_state,
        item.dispute_reason.as_deref(),
        new_dispute_work_item_id,
        item.promised_date,
        item.promise_note.as_deref(),
        None, // settled_at clears on reopen
        None, // closed_command_id clears on reopen
        None, // close_kind clears on reopen
    )
    .await?;

    let new_settlement_allocated = settlement.allocated_total - allocation.amount;
    let new_residual = settlement.declared_total - new_settlement_allocated;
    rows::update_settlement_balances(
        tx,
        &settlement,
        &new_settlement_allocated,
        &new_residual,
        SettlementLifecycle::Open,
        None,
    )
    .await?;

    Ok(ReverseOutcome {
        allocation_id: allocation.allocation_id,
        reversal_id,
        open_item_id: item.open_item_id,
        settlement_id: settlement.settlement_id,
        amount: allocation.amount,
        item_open_amount: new_open,
        item_lifecycle: OpenItemLifecycle::Open,
        settlement_residual: new_residual,
        reversal_journal_id: reversal_journal,
    })
}
