//! Open-item + debit-note-source materialization at document ISSUE
//! (§11.2/§11.3): the payable open item derives from the frozen issued
//! BILL — gross total, currency, due date + early-discount pair from the
//! issue-time schedule (vendor terms resolved by C02 anchored on the
//! vendor invoice date), control account resolved through the
//! account-role mapping (never name heuristics), the issue journal and
//! snapshot digest — plus the bill's beneficiary pin for payment gating.
//! Drafts and non-posting kinds never materialize.
//!
//! Vendor debit notes materialize as `DEBIT_NOTE` settlement sources —
//! the credit's application against payables is the same typed
//! allocation lifecycle as declared payments (§11.3).
//!
//! `on_document_issued` is the same logic handed a header C02 already
//! locked mid-issue — the controller wires it into `issue_document` so
//! the item materializes atomically with the issue journal (FIN-005).
//! Until then `payables.open_item.materialize` converges the same rows
//! idempotently, and `payables.bill.post` calls it directly in the post
//! transaction (so the lane is fully self-contained today).

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::types::{DocumentHeader, DocumentKind, DocumentStatus};
use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::AccountRole;

use super::digest;
use super::error::PayableError;
use super::rows;
use super::types::*;

pub struct MaterializeOutcome {
    pub header_id: Uuid,
    pub kind: DocumentKind,
    /// Set when the document materialized an open item (BILL).
    pub open_item_id: Option<Uuid>,
    /// Set when the document materialized a settlement source
    /// (DEBIT_NOTE).
    pub settlement_id: Option<Uuid>,
    /// `false` when the rows already existed — replay converges.
    pub created: bool,
}

/// Resolve `chart_of_accounts.account_number` by id.
async fn account_number_of(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<String, PayableError> {
    let row = tx
        .query_one(super::rowutil::stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(PayableError::storage)?;
    let row =
        row.ok_or_else(|| PayableError::dependency(format!("account_missing:{account_id}")))?;
    super::rowutil::req_str(&row, "account_number")
}

/// Materialize from a header the caller already holds (C02's issue path
/// passes its `FOR UPDATE` row; the standalone command locks it first).
/// Also converges the bill's lifecycle to POSTED when a registered bill
/// exists — an issued BILL always carries its payable, never half-state.
pub async fn materialize_header(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
) -> Result<MaterializeOutcome, PayableError> {
    if header.status != DocumentStatus::Issued {
        return Err(PayableError::forbidden(format!(
            "document_not_issued:{}",
            header.status.as_str()
        )));
    }
    match header.kind {
        DocumentKind::Bill => {
            materialize_bill(tx, ctx, inv, header)
                .await
                .map(|result| MaterializeOutcome {
                    header_id: header.header_id,
                    kind: header.kind,
                    open_item_id: result.map(|(id, _)| id),
                    settlement_id: None,
                    created: result.map(|(_, c)| c).unwrap_or(false),
                })
        }
        DocumentKind::DebitNote => {
            materialize_debit_note(tx, ctx, inv, header)
                .await
                .map(|(id, created)| MaterializeOutcome {
                    header_id: header.header_id,
                    kind: header.kind,
                    open_item_id: None,
                    settlement_id: Some(id),
                    created,
                })
        }
        DocumentKind::Quote => Err(PayableError::forbidden(
            "quote_never_materializes:non_posting_kind",
        )),
        DocumentKind::Invoice | DocumentKind::CreditNote => {
            Err(PayableError::forbidden("receivable_side_out_of_scope:C03"))
        }
    }
}

/// Standalone command handler — lock the header, then converge.
pub async fn materialize(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &MaterializeSpec,
) -> Result<MaterializeOutcome, PayableError> {
    let header = doc_rows::get_header_for_update(tx, &ctx.entity_id(), &spec.header_id)
        .await?
        .ok_or_else(|| PayableError::not_found("commercial_headers_v2", spec.header_id))?;
    materialize_header(tx, ctx, inv, &header).await
}

async fn materialize_bill(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
) -> Result<Option<(Uuid, bool)>, PayableError> {
    // A zero-gross bill owes nothing — the document is legal under the
    // C02 issue kernel, so materialization is a no-op rather than a
    // failure (nothing to age, allocate, or settle).
    if header.gross_total <= Decimal::ZERO {
        return Ok(None);
    }
    let entity_id = ctx.entity_id();
    let book_id = header
        .book_id
        .ok_or_else(|| PayableError::dependency("bill_book_missing"))?;
    let party_id = header
        .party_id
        .ok_or_else(|| PayableError::dependency("bill_party_missing"))?;
    let journal_id = header
        .journal_id
        .ok_or_else(|| PayableError::dependency("bill_journal_missing"))?;
    let posted_date = header
        .accounting_date
        .ok_or_else(|| PayableError::dependency("bill_posting_date_missing"))?;
    let snapshot_digest = header
        .snapshot_digest
        .clone()
        .ok_or_else(|| PayableError::dependency("bill_snapshot_missing"))?;
    let document_number = header
        .document_number
        .clone()
        .ok_or_else(|| PayableError::dependency("bill_number_missing"))?;

    // Due date + early-discount pair frozen at issue on the schedule row.
    let schedule = rows::get_schedule(tx, &header.header_id)
        .await?
        .ok_or_else(|| PayableError::dependency("schedule_missing"))?;

    // Control account through the role mapping — no name heuristics.
    let control_account_id =
        account_roles::resolve_account(tx, book_id, AccountRole::ApControl, Some(&header.currency))
            .await?
            .ok_or_else(|| {
                PayableError::dependency(format!("role_unmapped:AP_CONTROL:{}", header.currency))
            })?;
    let control_account_number = account_number_of(tx, &control_account_id).await?;

    // The registering bill carries the beneficiary pin onto the item.
    let bill = rows::get_bill_by_header(tx, &entity_id, &header.header_id).await?;
    let (bill_id, beneficiary_id, beneficiary_revision) = match &bill {
        Some(b) => (Some(b.bill_id), b.beneficiary_id, b.beneficiary_revision),
        None => (None, None, None),
    };

    let open_item_id = digest::open_item_identity(&entity_id, &header.header_id);
    let item = OpenItem {
        open_item_id,
        entity_id,
        origin_header_id: header.header_id,
        bill_id,
        party_id,
        book_id,
        document_number,
        currency: header.currency.clone(),
        original_amount: header.gross_total,
        posted_date,
        due_date: schedule.due_date,
        early_discount_percent: schedule.early_discount_percent,
        early_discount_before: schedule.early_discount_before,
        control_account_id,
        control_account_number,
        issue_journal_id: journal_id,
        snapshot_digest,
        beneficiary_id,
        beneficiary_revision,
        lifecycle: OpenItemLifecycle::Open,
        hold_state: HoldState::None,
        hold_reason: None,
        hold_work_item_id: None,
        allocated_total: Decimal::ZERO,
        open_amount: header.gross_total,
        event_seq: 1, // seq 1 is the MATERIALIZED event
        settled_at: None,
        closed_at: None,
        closed_command_id: None,
        close_kind: None,
        created_command_id: inv.command_id,
        created_at: None,
        updated_at: None,
        row_version: 1,
    };
    let Some(inserted) = rows::insert_open_item(tx, &entity_id, &item).await? else {
        // Already materialized — converge the bill lifecycle anyway (the
        // hook path can arrive before the lane's own post stamp).
        converge_bill_posted(tx, &entity_id, inv, header, open_item_id).await?;
        return Ok(Some((open_item_id, false)));
    };

    rows::insert_item_event(
        tx,
        &entity_id,
        &inserted.open_item_id,
        1,
        ItemEventKind::Materialized,
        &serde_json::json!({
            "origin_header_id": header.header_id.to_string(),
            "document_number": inserted.document_number,
            "original_amount": crate::render::format_money(&inserted.original_amount),
            "currency": inserted.currency,
            "due_date": inserted.due_date.to_db_string(),
        }),
        None,
        &inv.command_id,
        &digest::item_event_identity(&inv.command_id, "materialize"),
    )
    .await?;
    converge_bill_posted(tx, &entity_id, inv, header, inserted.open_item_id).await?;
    Ok(Some((inserted.open_item_id, true)))
}

/// An issued BILL always reflects its payable: when a registered bill
/// exists and has not yet been stamped POSTED (the controller's issue
/// hook path — an approval consumed through `issue_document`), converge
/// the lifecycle + post stamps from the frozen document facts. The
/// lane's own `bill.post` already stamped the row, in which case this
/// is a no-op.
async fn converge_bill_posted(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    inv: &Invocation,
    header: &DocumentHeader,
    open_item_id: Uuid,
) -> Result<(), PayableError> {
    let Some(bill) = rows::get_bill_by_header(tx, entity_id, &header.header_id).await? else {
        return Ok(());
    };
    if bill.lifecycle == BillLifecycle::Posted {
        return Ok(());
    }
    let bill = rows::get_bill_for_update(tx, entity_id, &bill.bill_id)
        .await?
        .ok_or_else(|| PayableError::dependency("bill_missing"))?;
    if bill.lifecycle == BillLifecycle::Posted {
        return Ok(());
    }
    if !matches!(
        bill.lifecycle,
        BillLifecycle::Received | BillLifecycle::Submitted | BillLifecycle::Approved
    ) {
        return Err(PayableError::dependency(format!(
            "posted_converge_terminal:{}",
            bill.lifecycle.as_str()
        )));
    }
    let document_number = header
        .document_number
        .clone()
        .ok_or_else(|| PayableError::dependency("bill_number_missing"))?;
    let journal_id = header
        .journal_id
        .ok_or_else(|| PayableError::dependency("bill_journal_missing"))?;
    let snapshot_digest = header
        .snapshot_digest
        .clone()
        .ok_or_else(|| PayableError::dependency("bill_snapshot_missing"))?;
    let seq = bill.event_seq + 1;
    rows::insert_bill_event(
        tx,
        entity_id,
        &bill.bill_id,
        seq,
        BillEventKind::Posted,
        &serde_json::json!({
            "header_id": bill.header_id.to_string(),
            "document_number": document_number,
            "journal_id": journal_id.to_string(),
            "open_item_id": open_item_id.to_string(),
            "snapshot_digest": snapshot_digest,
            "converged_via": "issue_hook",
        }),
        &inv.command_id,
        &digest::bill_event_identity(&inv.command_id, "posted"),
    )
    .await?;
    rows::update_bill(
        tx,
        &bill,
        BillLifecycle::Posted,
        bill.duplicate_state,
        bill.duplicate_work_item_id,
        bill.duplicate_of_bill_id,
        bill.approval_id,
        bill.planned_accounting_date,
        bill.request_nonce,
        Some(&document_number),
        Some(journal_id),
        Some(&snapshot_digest),
        Some(open_item_id),
        seq,
    )
    .await?;
    Ok(())
}

async fn materialize_debit_note(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
) -> Result<(Uuid, bool), PayableError> {
    let entity_id = ctx.entity_id();
    let party_id = header
        .party_id
        .ok_or_else(|| PayableError::dependency("debit_note_party_missing"))?;
    let accounting_date = header
        .accounting_date
        .ok_or_else(|| PayableError::dependency("debit_note_posting_date_missing"))?;
    let source_ref = header.header_id.to_string();
    let settlement_id =
        digest::settlement_identity(&entity_id, SettlementKind::DebitNote.as_str(), &source_ref);
    let s = SettlementSource {
        settlement_id,
        entity_id,
        kind: SettlementKind::DebitNote,
        source_ref,
        party_id,
        book_id: header.book_id,
        currency: header.currency.clone(),
        declared_total: header.gross_total,
        allocated_total: Decimal::ZERO,
        residual: header.gross_total,
        accounting_date,
        journal_id: header.journal_id,
        beneficiary_id: None,
        beneficiary_revision: None,
        lifecycle: SettlementLifecycle::Open,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    match rows::insert_settlement(tx, &s).await? {
        Some(inserted) => Ok((inserted.settlement_id, true)),
        None => Ok((settlement_id, false)),
    }
}
