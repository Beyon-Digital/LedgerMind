//! The allocation engine (§11.3): typed APPLY/REVERSAL events between a
//! settlement source (declared payment, vendor debit note, write-off,
//! void absorb) and payable open items. Settlement and item rows lock
//! `FOR UPDATE` in stable order (settlement first, then items sorted by
//! id); residual arithmetic runs under those locks so concurrent
//! allocations linearize — a loser sees `INSUFFICIENT_RESIDUAL` and
//! rolls back cleanly. The derived figures (`allocated_total`,
//! `open_amount`, `residual`) are the only columns money moves through —
//! CHECK constraints keep them arithmetically tied to the events.
//!
//! Two payable-specific gates beyond the AR mirror:
//! * an ON_HOLD item refuses allocation (`item_on_hold`) — the hold
//!   axis is the payment-prep brake;
//! * a `PAYMENT` source carries a beneficiary pin — apply re-verifies
//!   `beneficiaries.current_revision` so a bank-detail change after the
//!   payment was declared blocks its allocation (`beneficiary_moved`),
//!   which is the §11.2 invalidation C01's revision chain is for.
//!
//! Payment-kind applies materialize the document-level settlement fact
//! in `commercial_document_payments` (PAYABLE side); debit notes and
//! write-offs leave it alone — their journals already posted at
//! issue/write-off time.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::posting as doc_posting;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::{DocumentKind, DocumentStatus};
use crate::finance::commercial::master_data::beneficiaries;
use crate::finance::workflow::workitem;

use super::digest;
use super::error::PayableError;
use super::rows;
use super::types::*;

/// The WorkItem `source_kind` the payables lane registers — the typed
/// pointer `resolve_source_items` clears on settlement/closure.
pub const WORKITEM_SOURCE_KIND: &str = "ap_open_items";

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

/// Pin the beneficiary's current detail revision on a declared payment —
/// the value applies re-verify.
async fn pin_beneficiary(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    beneficiary_id: &Uuid,
) -> Result<i64, PayableError> {
    let beneficiary = beneficiaries::get(tx, *beneficiary_id)
        .await
        .map_err(PayableError::from)?
        .ok_or_else(|| PayableError::not_found("beneficiaries", *beneficiary_id))?;
    if beneficiary.entity_id != *entity_id {
        return Err(PayableError::forbidden("beneficiary_scope_mismatch"));
    }
    if beneficiary.status.as_str() != "ACTIVE" {
        return Err(PayableError::forbidden("beneficiary_not_active"));
    }
    Ok(beneficiary.current_revision)
}

/// The §11.2 bank-detail gate: a declared payment whose pinned
/// beneficiary revision moved refuses further allocation.
async fn verify_beneficiary_pin(
    tx: &DatabaseTransaction,
    settlement: &SettlementSource,
) -> Result<(), PayableError> {
    let (Some(beneficiary_id), Some(pinned)) =
        (settlement.beneficiary_id, settlement.beneficiary_revision)
    else {
        return Ok(());
    };
    let current = beneficiaries::current_revision(tx, beneficiary_id)
        .await
        .map_err(PayableError::from)?;
    if current != Some(pinned) {
        return Err(PayableError::forbidden(format!(
            "beneficiary_moved:{beneficiary_id}:{pinned}->{current:?}"
        )));
    }
    Ok(())
}

/// Take the settlement row under `FOR UPDATE`, creating it lazily when
/// the spec names a not-yet-materialized source (a debit note issued
/// through C02 but never materialized, or a first-declared payment).
async fn resolve_settlement(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &SettlementSourceSpec,
) -> Result<(SettlementSource, bool), PayableError> {
    let entity_id = ctx.entity_id();
    match spec {
        SettlementSourceSpec::Payment {
            source_ref,
            declared_total,
            accounting_date,
            beneficiary_id,
        } => {
            let existing = rows::get_settlement_by_ref_for_update(
                tx,
                &entity_id,
                SettlementKind::Payment,
                source_ref,
            )
            .await?;
            if let Some(s) = existing {
                // A payment identity is bound to its declared material —
                // a second declaration with different facts conflicts.
                if &s.declared_total != declared_total {
                    return Err(PayableError::idempotency_conflict(
                        "ap_settlement_sources",
                        format!("{source_ref}:declared_total"),
                    ));
                }
                if s.accounting_date != *accounting_date {
                    return Err(PayableError::idempotency_conflict(
                        "ap_settlement_sources",
                        format!("{source_ref}:accounting_date"),
                    ));
                }
                if s.beneficiary_id != *beneficiary_id {
                    return Err(PayableError::idempotency_conflict(
                        "ap_settlement_sources",
                        format!("{source_ref}:beneficiary_id"),
                    ));
                }
                return Ok((s, false));
            }
            Ok((build_settlement(tx, spec, ctx, inv).await?, true))
        }
        SettlementSourceSpec::DebitNote { debit_header_id } => {
            let source_ref = debit_header_id.to_string();
            // The header lock serializes apply against `void_document`:
            // a debit note whose issue journal was reversed can never
            // back new allocations, whether or not its settlement row
            // already exists.
            let header = doc_rows::get_header_for_update(tx, &entity_id, debit_header_id)
                .await?
                .ok_or_else(|| PayableError::not_found("commercial_headers_v2", debit_header_id))?;
            if header.status != DocumentStatus::Issued {
                return Err(PayableError::forbidden(format!(
                    "debit_note_not_issued:{}",
                    header.status.as_str()
                )));
            }
            if header.kind != DocumentKind::DebitNote {
                return Err(PayableError::forbidden(format!(
                    "not_a_debit_note:{}",
                    header.kind.as_str()
                )));
            }
            let existing = rows::get_settlement_by_ref_for_update(
                tx,
                &entity_id,
                SettlementKind::DebitNote,
                &source_ref,
            )
            .await?;
            if let Some(s) = existing {
                return Ok((s, false));
            }
            // Lazy materialization: the debit note may have issued
            // before its materialize command ran — converge here.
            let s = SettlementSource {
                settlement_id: digest::settlement_identity(
                    &entity_id,
                    SettlementKind::DebitNote.as_str(),
                    &source_ref,
                ),
                entity_id,
                kind: SettlementKind::DebitNote,
                source_ref,
                party_id: header
                    .party_id
                    .ok_or_else(|| PayableError::dependency("debit_note_party_missing"))?,
                book_id: header.book_id,
                currency: header.currency.clone(),
                declared_total: header.gross_total,
                allocated_total: Decimal::ZERO,
                residual: header.gross_total,
                accounting_date: header
                    .accounting_date
                    .ok_or_else(|| PayableError::dependency("debit_note_posting_missing"))?,
                journal_id: header.journal_id,
                beneficiary_id: None,
                beneficiary_revision: None,
                lifecycle: SettlementLifecycle::Open,
                created_command_id: inv.command_id,
                created_at: None,
                row_version: 1,
            };
            Ok((s, true))
        }
    }
}

async fn build_settlement(
    tx: &DatabaseTransaction,
    spec: &SettlementSourceSpec,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
) -> Result<SettlementSource, PayableError> {
    let entity_id = ctx.entity_id();
    match spec {
        SettlementSourceSpec::Payment {
            source_ref,
            declared_total,
            accounting_date,
            beneficiary_id,
        } => {
            if source_ref.trim().is_empty() || source_ref.len() > 127 {
                return Err(PayableError::forbidden("payment_ref_invalid"));
            }
            if *declared_total <= Decimal::ZERO {
                return Err(PayableError::forbidden("payment_amount_not_positive"));
            }
            let beneficiary_revision = match beneficiary_id {
                Some(bid) => Some(pin_beneficiary(tx, &entity_id, bid).await?),
                None => None,
            };
            Ok(SettlementSource {
                settlement_id: digest::settlement_identity(
                    &entity_id,
                    SettlementKind::Payment.as_str(),
                    source_ref,
                ),
                entity_id,
                kind: SettlementKind::Payment,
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
                beneficiary_id: *beneficiary_id,
                beneficiary_revision,
                lifecycle: SettlementLifecycle::Open,
                created_command_id: inv.command_id,
                created_at: None,
                row_version: 1,
            })
        }
        SettlementSourceSpec::DebitNote { .. } => {
            unreachable!("debit notes resolve through their header")
        }
    }
}

/// `payables.allocation.apply` handler.
pub async fn apply(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ApplySpec,
) -> Result<ApplyOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    if spec.targets.is_empty() {
        return Err(PayableError::forbidden("targets_required"));
    }

    // Settlement first (stable lock order), then targets sorted by id.
    let (mut settlement, mut settlement_created) =
        resolve_settlement(tx, ctx, inv, &spec.source).await?;
    if settlement.lifecycle == SettlementLifecycle::Reversed {
        return Err(PayableError::forbidden("settlement_reversed"));
    }

    // Bank-detail changes after declaration block the payment's use.
    if settlement.kind == SettlementKind::Payment {
        verify_beneficiary_pin(tx, &settlement).await?;
    }

    let mut sorted_targets = spec.targets.clone();
    sorted_targets.sort_by_key(|t| t.open_item_id);
    for w in sorted_targets.windows(2) {
        if w[0].open_item_id == w[1].open_item_id {
            return Err(PayableError::forbidden("duplicate_target"));
        }
    }

    let mut items: Vec<OpenItem> = Vec::with_capacity(sorted_targets.len());
    for target in &sorted_targets {
        let item = rows::get_open_item_for_update(tx, &entity_id, &target.open_item_id)
            .await?
            .ok_or_else(|| PayableError::not_found("ap_open_items", target.open_item_id))?;
        items.push(item);
    }

    // Payment identity carries no party/currency — they derive from the
    // targets at first use and bind forever after.
    if settlement.kind == SettlementKind::Payment && settlement_created {
        settlement.party_id = items[0].party_id;
        settlement.currency = items[0].currency.clone();
        settlement.book_id = Some(items[0].book_id);
    }

    if settlement_created {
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
                .ok_or_else(|| PayableError::dependency("settlement_disappeared"))?;
                // Concurrent declaration with different material is a
                // real conflict, not a race.
                if won.declared_total != settlement.declared_total
                    || won.accounting_date != settlement.accounting_date
                    || won.currency != settlement.currency
                {
                    return Err(PayableError::idempotency_conflict(
                        "ap_settlement_sources",
                        settlement.source_ref,
                    ));
                }
                won
            }
        };
        // Only the insert's winner created the row.
        settlement_created = settlement.created_command_id == inv.command_id;
    }

    // Whole-batch validation before any write — a denied apply leaves
    // nothing behind.
    let mut running_residual = settlement.residual;
    for (target, item) in sorted_targets.iter().zip(items.iter()) {
        if target.amount <= Decimal::ZERO {
            return Err(PayableError::forbidden("amount_not_positive"));
        }
        if item.lifecycle != OpenItemLifecycle::Open {
            return Err(PayableError::forbidden(format!(
                "item_not_open:{}",
                item.lifecycle.as_str()
            )));
        }
        if item.hold_state == HoldState::OnHold {
            return Err(PayableError::forbidden(format!(
                "item_on_hold:{}",
                target.open_item_id
            )));
        }
        if item.currency != settlement.currency {
            return Err(PayableError::forbidden(format!(
                "currency_mismatch:{}:{}",
                settlement.currency, item.currency
            )));
        }
        if item.party_id != settlement.party_id {
            return Err(PayableError::forbidden(format!(
                "party_mismatch:{}",
                target.open_item_id
            )));
        }
        // A bound settlement can only clear payables in its own book —
        // the debit note's AP-control leg already posted there, and a
        // payment binds to the book of its first target.
        if let Some(book) = settlement.book_id {
            if book != item.book_id {
                return Err(PayableError::forbidden(format!(
                    "book_mismatch:{}",
                    target.open_item_id
                )));
            }
        }
        if target.amount > item.open_amount {
            return Err(PayableError::insufficient_residual(format!(
                "item_residual:{}:{}",
                target.open_item_id, item.open_amount
            )));
        }
        if let Some(reason) = crate::finance::payment_runs::guard::clearing_blocked(
            tx,
            entity_id,
            target.open_item_id,
            target.amount,
            item.open_amount,
        )
        .await
        .map_err(PayableError::storage)?
        {
            return Err(PayableError::forbidden(reason));
        }
        if target.amount > running_residual {
            return Err(PayableError::insufficient_residual(format!(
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

        let payment_id = if settlement.kind == SettlementKind::Payment {
            // settlement_ref is VARCHAR(63) + unique per entity — the
            // payment ref prefixes (≤26 chars, readable) and the
            // allocation id disambiguates repeated part-applies of the
            // same payment to the same item.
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
            item.hold_state,
            item.hold_reason.as_deref(),
            item.hold_work_item_id,
            settled_at,
            item.closed_command_id,
            item.close_kind,
        )
        .await?;

        // Settling resolves the item's open payable WorkItems in the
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
            .map_err(PayableError::from)?;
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

/// `payables.allocation.reverse` handler — appends the REVERSAL event
/// and restores both residuals. Write-off reversals commit the mirrored
/// write-off journal in the same transaction.
pub async fn reverse(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReverseSpec,
) -> Result<ReverseOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    let allocation = rows::get_allocation(tx, &entity_id, &spec.allocation_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_allocation_events", spec.allocation_id))?;
    if allocation.kind != AllocationKind::Apply {
        return Err(PayableError::forbidden("reversal_targets_apply_only"));
    }
    if rows::get_reversal_of(tx, &allocation.allocation_id)
        .await?
        .is_some()
    {
        return Err(PayableError::forbidden("allocation_already_reversed"));
    }

    // Lock order: settlement, then the item.
    let settlement = rows::get_settlement_for_update(tx, &entity_id, &allocation.settlement_id)
        .await?
        .ok_or_else(|| {
            PayableError::not_found("ap_settlement_sources", allocation.settlement_id)
        })?;
    let item = rows::get_open_item_for_update(tx, &entity_id, &allocation.open_item_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_open_items", allocation.open_item_id))?;

    if settlement.kind == SettlementKind::VoidAbsorb {
        return Err(PayableError::forbidden("void_absorb_irreversible"));
    }
    // The tax stays owed to the authority for as long as the bill stands.
    if settlement.kind == SettlementKind::Withholding {
        return Err(PayableError::forbidden("withholding_irreversible"));
    }
    if settlement.lifecycle == SettlementLifecycle::Reversed {
        return Err(PayableError::forbidden("settlement_reversed"));
    }
    if item.book_id != spec.book_id {
        return Err(PayableError::forbidden("book_mismatch"));
    }
    if item.close_kind == Some(CloseKind::Voided) {
        return Err(PayableError::forbidden("voided_item_terminal"));
    }

    // Reversing a write-off posts the mirror of its journal.
    let reversal_journal = if settlement.kind == SettlementKind::WriteOff {
        let journal_id = settlement
            .journal_id
            .ok_or_else(|| PayableError::dependency("writeoff_journal_missing"))?;
        let mirror = doc_posting::load_journal_mirror(tx, &journal_id)
            .await
            .map_err(PayableError::from)?;
        if mirror.is_empty() {
            return Err(PayableError::dependency(format!(
                "writeoff_journal_lines_missing:{journal_id}"
            )));
        }
        let description = format!(
            "Reversal of write-off on payable open item {} (allocation {})",
            item.open_item_id, allocation.allocation_id
        );
        let (jid, _num) = doc_posting::commit_journal(
            tx,
            inv,
            item.book_id,
            &spec.accounting_date,
            &description,
            mirror,
            "writeoff-reversal-journal",
        )
        .await
        .map_err(PayableError::from)?;
        Some(jid)
    } else {
        None
    };

    let reversal_id = digest::allocation_identity(&inv.command_id, "reverse:0");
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
        &digest::item_event_identity(&inv.command_id, "unallocated:0"),
    )
    .await?;

    // Reopen restores the OPEN lifecycle; an existing hold survives the
    // reversal — the payment block is orthogonal to allocation state.
    rows::update_open_item(
        tx,
        &item,
        &new_allocated,
        &new_open,
        OpenItemLifecycle::Open,
        seq,
        item.hold_state,
        item.hold_reason.as_deref(),
        item.hold_work_item_id,
        None, // settled_at clears on reopen
        None, // closed_command_id clears on reopen
        None, // close_kind clears on reopen
    )
    .await?;

    // A reopened item that was flagged for review gets its payable task
    // back — the settle that resolved the old WorkItem is gone, so a
    // fresh task raises under the item's new row version.
    if item.hold_state == HoldState::OnHold {
        workitem::create(
            tx,
            ctx,
            &super::lifecycle::hold_workitem(&item, item.row_version + 1, None),
        )
        .await
        .map_err(PayableError::from)?;
    }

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
