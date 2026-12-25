//! The non-allocation lifecycle commands (§11.2): write-off (the only
//! one that posts — `DR AP control / CR revenue-default` relief for the
//! item's residual inside the command's posting scope), hold/release
//! (the payment-prep brake — raises/resolves WorkItems in the same
//! commit), and close (manual on zero residual, or VOID_ABSORB when the
//! origin document was voided).
//!
//! Nothing here edits money columns directly — every balance change is
//! an allocation event through the same `rows` primitives the apply
//! engine uses.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::posting as doc_posting;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::DocumentStatus;
use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

use super::allocations::WORKITEM_SOURCE_KIND;
use super::digest;
use super::error::PayableError;
use super::rows;
use super::rowutil as ru;
use super::types::*;

pub struct WriteOffOutcome {
    pub open_item_id: Uuid,
    pub settlement_id: Uuid,
    pub allocation_id: Uuid,
    pub journal_id: Uuid,
    pub journal_number: String,
    pub written_off_amount: Decimal,
}

pub struct HoldOutcome {
    pub open_item_id: Uuid,
    pub work_item_id: Uuid,
    pub work_item_created: bool,
}

pub struct LifecycleOutcome {
    pub open_item_id: Uuid,
    pub lifecycle: OpenItemLifecycle,
    pub hold_state: HoldState,
}

async fn account_number_of(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<String, PayableError> {
    let row = tx
        .query_one(ru::stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    let row =
        row.ok_or_else(|| PayableError::dependency(format!("account_missing:{account_id}")))?;
    ru::req_str(&row, "account_number")
}

/// `payables.open_item.write_off` — full-residual write-off (vendor debt
/// relief): posts the relief journal, creates the WRITE_OFF settlement
/// absorbing the residual, and moves the item to `WRITTEN_OFF` — all in
/// this command's transaction. Reversal restores AP through
/// `allocation.reverse`.
pub async fn write_off(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &WriteOffSpec,
) -> Result<WriteOffOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    let item = rows::get_open_item_for_update(tx, &entity_id, &spec.open_item_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_open_items", spec.open_item_id))?;
    if item.lifecycle != OpenItemLifecycle::Open {
        return Err(PayableError::forbidden(format!(
            "item_not_open:{}",
            item.lifecycle.as_str()
        )));
    }
    if item.hold_state == HoldState::OnHold {
        return Err(PayableError::forbidden("held_item_cannot_write_off"));
    }
    if item.book_id != spec.book_id {
        return Err(PayableError::forbidden("book_mismatch"));
    }
    if spec.reason.trim().is_empty() {
        return Err(PayableError::forbidden("write_off_requires_reason"));
    }
    if item.open_amount <= Decimal::ZERO {
        return Err(PayableError::insufficient_residual(format!(
            "item_residual:{}:{}",
            item.open_item_id, item.open_amount
        )));
    }
    if let Some(reason) = crate::finance::payment_runs::guard::clearing_blocked(
        tx,
        entity_id,
        item.open_item_id,
        item.open_amount,
        item.open_amount,
    )
    .await
    .map_err(PayableError::storage)?
    {
        return Err(PayableError::forbidden(reason));
    }

    let relief_account_id = account_roles::resolve_account(
        tx,
        item.book_id,
        AccountRole::RevenueDefault,
        Some(&item.currency),
    )
    .await?
    .ok_or_else(|| {
        PayableError::dependency(format!("role_unmapped:REVENUE_DEFAULT:{}", item.currency))
    })?;
    let relief_number = account_number_of(tx, &relief_account_id).await?;

    // DR AP control / CR revenue-default relief for the residual.
    let lines = vec![
        serde_json::json!({
            "account_number": item.control_account_number,
            "debit": crate::render::format_money(&item.open_amount),
            "credit": crate::render::format_money(&Decimal::ZERO),
        }),
        serde_json::json!({
            "account_number": relief_number,
            "debit": crate::render::format_money(&Decimal::ZERO),
            "credit": crate::render::format_money(&item.open_amount),
        }),
    ];
    let description = format!(
        "Write-off of payable {} (open item {}): {}",
        item.document_number, item.open_item_id, spec.reason
    );
    let (journal_id, journal_number) = doc_posting::commit_journal(
        tx,
        inv,
        item.book_id,
        &spec.accounting_date,
        &description,
        lines,
        "write-off-journal",
    )
    .await
    .map_err(PayableError::from)?;

    // The write-off absorbs the residual as a settlement whose only
    // allocation is this command's — the same typed lifecycle as any
    // other settlement.
    let source_ref = format!("write-off:{}:{}", item.open_item_id, inv.command_id);
    let settlement = SettlementSource {
        settlement_id: digest::settlement_identity(
            &entity_id,
            SettlementKind::WriteOff.as_str(),
            &source_ref,
        ),
        entity_id,
        kind: SettlementKind::WriteOff,
        source_ref,
        party_id: item.party_id,
        book_id: Some(item.book_id),
        currency: item.currency.clone(),
        declared_total: item.open_amount,
        allocated_total: Decimal::ZERO,
        residual: item.open_amount,
        accounting_date: spec.accounting_date,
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
        .ok_or_else(|| PayableError::dependency("writeoff_settlement_conflict"))?;

    let allocation_id = digest::allocation_identity(&inv.command_id, "write-off");
    let mut seq = item.event_seq + 1;
    let alloc_seq = seq;
    seq += 1;
    rows::insert_allocation(
        tx,
        &entity_id,
        &item.open_item_id,
        &settlement.settlement_id,
        alloc_seq,
        AllocationKind::Apply,
        &item.open_amount,
        &item.currency,
        &spec.accounting_date,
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
        ItemEventKind::WrittenOff,
        &serde_json::json!({
            "allocation_id": allocation_id.to_string(),
            "settlement_id": settlement.settlement_id.to_string(),
            "journal_id": journal_id.to_string(),
            "journal_number": journal_number,
            "amount": crate::render::format_money(&item.open_amount),
            "reason": spec.reason,
        }),
        Some(allocation_id),
        &inv.command_id,
        &digest::item_event_identity(&inv.command_id, "write-off"),
    )
    .await?;

    rows::update_settlement_balances(
        tx,
        &settlement,
        &item.open_amount,
        &Decimal::ZERO,
        SettlementLifecycle::Exhausted,
        Some(journal_id),
    )
    .await?;

    rows::update_open_item(
        tx,
        &item,
        &(item.allocated_total + item.open_amount),
        &Decimal::ZERO,
        OpenItemLifecycle::WrittenOff,
        seq,
        item.hold_state,
        item.hold_reason.as_deref(),
        item.hold_work_item_id,
        Some(chrono::Utc::now()),
        item.closed_command_id,
        item.close_kind,
    )
    .await?;

    workitem::resolve_source_items(
        tx,
        WORKITEM_SOURCE_KIND,
        &item.open_item_id.to_string(),
        "written_off",
        inv.command_id,
    )
    .await
    .map_err(PayableError::from)?;

    Ok(WriteOffOutcome {
        open_item_id: item.open_item_id,
        settlement_id: settlement.settlement_id,
        allocation_id,
        journal_id,
        journal_number,
        written_off_amount: item.open_amount,
    })
}

/// The `ap.hold` payment-review WorkItem for an item — the dedupe key is
/// versioned (`ap-hold:{open_item_id}:{source_version}`) because
/// RESOLVED WorkItems are terminal: every raise epoch gets its own row,
/// the resolved task stays as audit, and replays of the same command
/// still dedupe on the same version. Reused by `allocations::reverse`,
/// which re-raises the task when a reversal reopens a held item.
pub(crate) fn hold_workitem(
    item: &OpenItem,
    source_version: i64,
    due_at: Option<DateTime<Utc>>,
) -> NewWorkItem {
    NewWorkItem {
        item_type: "ap.hold".to_string(),
        book_id: Some(item.book_id),
        source_kind: Some(WORKITEM_SOURCE_KIND.to_string()),
        source_id: Some(item.open_item_id.to_string()),
        source_version: Some(source_version),
        title_key: "workitem.ap.hold".to_string(),
        safe_parameters: serde_json::json!({
            "open_item_id": item.open_item_id.to_string(),
            "document_number": item.document_number,
            "party_id": item.party_id.to_string(),
            "open_amount": crate::render::format_money(&item.open_amount),
            "currency": item.currency,
            "due_date": item.due_date.to_db_string(),
        }),
        reason_code: Some("payment_hold".to_string()),
        priority: 70,
        due_at,
        queue: "payables".to_string(),
        available_actions: serde_json::json!([
            {
                "action_id": "ap.release-hold",
                "command_type": "payables.open_item.release_hold",
                "contract_version": 1,
                "label_key": "workitem.ap.release_hold",
                "input_schema": { "open_item_id": "uuid", "resolution": "string" },
                "prefilled": { "open_item_id": item.open_item_id.to_string() },
                "risk_class": "WRITE",
                "requires_confirmation": true,
                "requires_approval": false,
            },
        ]),
        blocked_reasons: serde_json::json!([]),
        evidence_refs: serde_json::json!([
            { "kind": "document", "ref": item.origin_header_id.to_string() },
            { "kind": "snapshot_digest", "ref": item.snapshot_digest },
        ]),
        required: false,
        dedupe_key: format!("ap-hold:{}:{}", item.open_item_id, source_version),
    }
}

/// `payables.open_item.hold` — parks an open item for payment review:
/// the hold axis blocks allocation (the payment-prep brake) and raises
/// the payables WorkItem (dedupe-stable per raise epoch).
pub async fn hold(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &HoldSpec,
) -> Result<HoldOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    let item = rows::get_open_item_for_update(tx, &entity_id, &spec.open_item_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_open_items", spec.open_item_id))?;
    if item.lifecycle != OpenItemLifecycle::Open {
        return Err(PayableError::forbidden(format!(
            "item_not_open:{}",
            item.lifecycle.as_str()
        )));
    }
    if spec.reason.trim().is_empty() {
        return Err(PayableError::forbidden("hold_requires_reason"));
    }

    let (wi, deduped) = workitem::create(
        tx,
        ctx,
        &hold_workitem(&item, item.row_version, spec.due_at),
    )
    .await
    .map_err(PayableError::from)?;

    let seq = item.event_seq + 1;
    rows::insert_item_event(
        tx,
        &entity_id,
        &item.open_item_id,
        seq,
        ItemEventKind::HoldPlaced,
        &serde_json::json!({
            "reason": spec.reason,
            "work_item_id": wi.work_item_id.to_string(),
        }),
        None,
        &inv.command_id,
        &digest::item_event_identity(&inv.command_id, "hold"),
    )
    .await?;

    rows::update_open_item(
        tx,
        &item,
        &item.allocated_total,
        &item.open_amount,
        item.lifecycle,
        seq,
        HoldState::OnHold,
        Some(spec.reason.as_str()),
        Some(wi.work_item_id),
        item.settled_at,
        item.closed_command_id,
        item.close_kind,
    )
    .await?;

    Ok(HoldOutcome {
        open_item_id: item.open_item_id,
        work_item_id: wi.work_item_id,
        work_item_created: !deduped,
    })
}

/// `payables.open_item.release_hold` — clears the hold axis and resolves
/// the item's payables WorkItems atomically.
pub async fn release_hold(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ReleaseHoldSpec,
) -> Result<LifecycleOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    let item = rows::get_open_item_for_update(tx, &entity_id, &spec.open_item_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_open_items", spec.open_item_id))?;
    if item.hold_state != HoldState::OnHold {
        return Err(PayableError::forbidden("not_on_hold"));
    }
    if spec.resolution.trim().is_empty() {
        return Err(PayableError::forbidden("resolution_required"));
    }

    let seq = item.event_seq + 1;
    rows::insert_item_event(
        tx,
        &entity_id,
        &item.open_item_id,
        seq,
        ItemEventKind::HoldReleased,
        &serde_json::json!({ "resolution": spec.resolution }),
        None,
        &inv.command_id,
        &digest::item_event_identity(&inv.command_id, "release-hold"),
    )
    .await?;

    rows::update_open_item(
        tx,
        &item,
        &item.allocated_total,
        &item.open_amount,
        item.lifecycle,
        seq,
        HoldState::None,
        item.hold_reason.as_deref(),
        item.hold_work_item_id,
        item.settled_at,
        item.closed_command_id,
        item.close_kind,
    )
    .await?;

    workitem::resolve_source_items(
        tx,
        WORKITEM_SOURCE_KIND,
        &item.open_item_id.to_string(),
        &spec.resolution,
        inv.command_id,
    )
    .await
    .map_err(PayableError::from)?;

    Ok(LifecycleOutcome {
        open_item_id: item.open_item_id,
        lifecycle: item.lifecycle,
        hold_state: HoldState::None,
    })
}

/// `payables.open_item.close` — terminal close. A voided origin
/// document absorbs any remaining residual through a VOID_ABSORB
/// settlement (the void journal already mirrored the payable — no new
/// posting here). An issued document only closes at zero residual —
/// anything else goes through write-off.
pub async fn close(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CloseSpec,
) -> Result<LifecycleOutcome, PayableError> {
    let entity_id = ctx.entity_id();
    let item = rows::get_open_item_for_update(tx, &entity_id, &spec.open_item_id)
        .await?
        .ok_or_else(|| PayableError::not_found("ap_open_items", spec.open_item_id))?;
    if item.lifecycle == OpenItemLifecycle::Closed {
        return Err(PayableError::forbidden("already_closed"));
    }
    if let Some(reason) = crate::finance::payment_runs::guard::clearing_blocked(
        tx,
        entity_id,
        item.open_item_id,
        item.open_amount,
        item.open_amount,
    )
    .await
    .map_err(PayableError::storage)?
    {
        return Err(PayableError::forbidden(reason));
    }
    let header = doc_rows::get_header(tx, &entity_id, &item.origin_header_id)
        .await?
        .ok_or_else(|| PayableError::not_found("commercial_headers_v2", item.origin_header_id))?;
    let voided = header.status == DocumentStatus::Void;

    let mut seq = item.event_seq;
    let mut absorbed: Option<(Uuid, Uuid)> = None; // (settlement_id, allocation_id)
    if voided {
        if item.open_amount > Decimal::ZERO {
            // Absorb the residual — the void journal already carried the
            // reversal; this is pure allocation bookkeeping.
            let source_ref = format!("void:{}", item.origin_header_id);
            let settlement_id = digest::settlement_identity(
                &entity_id,
                SettlementKind::VoidAbsorb.as_str(),
                &source_ref,
            );
            let settlement = SettlementSource {
                settlement_id,
                entity_id,
                kind: SettlementKind::VoidAbsorb,
                source_ref,
                party_id: item.party_id,
                book_id: Some(item.book_id),
                currency: item.currency.clone(),
                declared_total: item.open_amount,
                allocated_total: Decimal::ZERO,
                residual: item.open_amount,
                accounting_date: item.posted_date,
                journal_id: header.void_journal_id,
                beneficiary_id: None,
                beneficiary_revision: None,
                lifecycle: SettlementLifecycle::Open,
                created_command_id: inv.command_id,
                created_at: None,
                row_version: 1,
            };
            let settlement = match rows::insert_settlement(tx, &settlement).await? {
                Some(s) => s,
                None => rows::get_settlement_for_update(tx, &entity_id, &settlement_id)
                    .await?
                    .ok_or_else(|| PayableError::dependency("void_absorb_missing"))?,
            };
            if settlement.lifecycle != SettlementLifecycle::Open
                || settlement.residual != item.open_amount
            {
                return Err(PayableError::idempotency_conflict(
                    "ap_settlement_sources",
                    settlement.source_ref,
                ));
            }

            let allocation_id = digest::allocation_identity(&inv.command_id, "void-absorb");
            seq += 1;
            let alloc_seq = seq;
            rows::insert_allocation(
                tx,
                &entity_id,
                &item.open_item_id,
                &settlement.settlement_id,
                alloc_seq,
                AllocationKind::Apply,
                &item.open_amount,
                &item.currency,
                &item.posted_date,
                None,
                header.void_journal_id,
                None,
                &inv.command_id,
                &allocation_id,
            )
            .await?;
            rows::update_settlement_balances(
                tx,
                &settlement,
                &item.open_amount,
                &Decimal::ZERO,
                SettlementLifecycle::Exhausted,
                None,
            )
            .await?;
            absorbed = Some((settlement.settlement_id, allocation_id));
        }
    } else {
        // Live document: only a fully-allocated item may close.
        if item.open_amount != Decimal::ZERO {
            return Err(PayableError::forbidden(
                "close_requires_zero_residual:use_write_off_or_allocation",
            ));
        }
        if item.hold_state == HoldState::OnHold {
            return Err(PayableError::forbidden("release_hold_first"));
        }
    }

    seq += 1;
    let close_kind = if voided {
        CloseKind::Voided
    } else {
        CloseKind::Manual
    };
    // A voided document clears its hold automatically — the payable no
    // longer exists to be paid.
    let new_hold = item.hold_state;
    rows::insert_item_event(
        tx,
        &entity_id,
        &item.open_item_id,
        seq,
        ItemEventKind::Closed,
        &serde_json::json!({
            "close_kind": close_kind.as_str(),
            "reason": spec.reason,
            "absorbed_amount": absorbed.map(|_| crate::render::format_money(&item.open_amount)),
            "settlement_id": absorbed.map(|a| a.0.to_string()),
        }),
        absorbed.map(|a| a.1),
        &inv.command_id,
        &digest::item_event_identity(&inv.command_id, "close"),
    )
    .await?;

    rows::update_open_item(
        tx,
        &item,
        &(item.allocated_total + item.open_amount),
        &Decimal::ZERO,
        OpenItemLifecycle::Closed,
        seq,
        new_hold,
        item.hold_reason.as_deref(),
        item.hold_work_item_id,
        item.settled_at,
        Some(inv.command_id),
        Some(close_kind),
    )
    .await?;

    workitem::resolve_source_items(
        tx,
        WORKITEM_SOURCE_KIND,
        &item.open_item_id.to_string(),
        if voided { "voided" } else { "closed" },
        inv.command_id,
    )
    .await
    .map_err(PayableError::from)?;

    Ok(LifecycleOutcome {
        open_item_id: item.open_item_id,
        lifecycle: OpenItemLifecycle::Closed,
        hold_state: new_hold,
    })
}
