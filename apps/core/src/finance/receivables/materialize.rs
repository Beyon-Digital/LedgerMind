//! Open-item + credit-source materialization at document ISSUE (§11.1):
//! the open item derives from the frozen issued document — gross total,
//! currency, due date + early-discount pair from the issue-time schedule
//! (C01 terms resolved by C02), control account resolved through the
//! account-role mapping (never name heuristics), the issue journal and
//! snapshot digest. Drafts and non-posting kinds never materialize.
//!
//! Credit notes materialize as `CREDIT_NOTE` settlement sources — the
//! credit's application against open items is the same typed allocation
//! lifecycle as receipts (§11.3).
//!
//! `on_document_issued` is the same logic handed a header C02 already
//! locked mid-issue — the controller wires it into `issue_document` so
//! the item materializes atomically with the issue journal (FIN-005).
//! Until then the standalone `open_item.materialize` command converges
//! the same rows idempotently.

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
use super::error::ReceivableError;
use super::rows;
use super::types::*;

pub struct MaterializeOutcome {
    pub header_id: Uuid,
    pub kind: DocumentKind,
    /// Set when the document materialized an open item (INVOICE).
    pub open_item_id: Option<Uuid>,
    /// Set when the document materialized a settlement source
    /// (CREDIT_NOTE).
    pub settlement_id: Option<Uuid>,
    /// `false` when the rows already existed — replay converges.
    pub created: bool,
}

/// Resolve `chart_of_accounts.account_number` by id.
async fn account_number_of(
    tx: &DatabaseTransaction,
    account_id: &Uuid,
) -> Result<String, ReceivableError> {
    let row = tx
        .query_one(super::rowutil::stmt(
            "SELECT account_number FROM chart_of_accounts WHERE id = $1::uuid",
            vec![account_id.to_string().into()],
        ))
        .await
        .map_err(ReceivableError::storage)?;
    let row =
        row.ok_or_else(|| ReceivableError::dependency(format!("account_missing:{account_id}")))?;
    super::rowutil::req_str(&row, "account_number")
}

/// Materialize from a header the caller already holds (C02's issue path
/// passes its `FOR UPDATE` row; the standalone command locks it first).
pub async fn materialize_header(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
) -> Result<MaterializeOutcome, ReceivableError> {
    if header.status != DocumentStatus::Issued {
        return Err(ReceivableError::forbidden(format!(
            "document_not_issued:{}",
            header.status.as_str()
        )));
    }
    match header.kind {
        DocumentKind::Invoice => materialize_invoice(tx, ctx, inv, header)
            .await
            .map(|result| MaterializeOutcome {
                header_id: header.header_id,
                kind: header.kind,
                open_item_id: result.map(|(id, _)| id),
                settlement_id: None,
                created: result.map(|(_, c)| c).unwrap_or(false),
            }),
        DocumentKind::CreditNote => {
            materialize_credit_note(tx, ctx, inv, header)
                .await
                .map(|result| MaterializeOutcome {
                    header_id: header.header_id,
                    kind: header.kind,
                    open_item_id: None,
                    settlement_id: result.map(|(id, _)| id),
                    created: result.map(|(_, c)| c).unwrap_or(false),
                })
        }
        DocumentKind::Quote => Err(ReceivableError::forbidden(
            "quote_never_materializes:non_posting_kind",
        )),
        DocumentKind::Bill | DocumentKind::DebitNote => {
            Err(ReceivableError::forbidden("payable_side_out_of_scope:C04"))
        }
    }
}

/// Standalone command handler — lock the header, then converge.
pub async fn materialize(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &MaterializeSpec,
) -> Result<MaterializeOutcome, ReceivableError> {
    let header = doc_rows::get_header_for_update(tx, &ctx.entity_id(), &spec.header_id)
        .await?
        .ok_or_else(|| ReceivableError::not_found("commercial_headers_v2", spec.header_id))?;
    materialize_header(tx, ctx, inv, &header).await
}

async fn materialize_invoice(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
) -> Result<Option<(Uuid, bool)>, ReceivableError> {
    // A zero-gross invoice collects nothing — the document is legal
    // under the C02 issue kernel, so materialization is a no-op rather
    // than a failure (nothing to age, allocate, or settle).
    if header.gross_total <= Decimal::ZERO {
        return Ok(None);
    }
    let entity_id = ctx.entity_id();
    let book_id = header
        .book_id
        .ok_or_else(|| ReceivableError::dependency("invoice_book_missing"))?;
    let party_id = header
        .party_id
        .ok_or_else(|| ReceivableError::dependency("invoice_party_missing"))?;
    let journal_id = header
        .journal_id
        .ok_or_else(|| ReceivableError::dependency("invoice_journal_missing"))?;
    let posted_date = header
        .accounting_date
        .ok_or_else(|| ReceivableError::dependency("invoice_posting_date_missing"))?;
    let snapshot_digest = header
        .snapshot_digest
        .clone()
        .ok_or_else(|| ReceivableError::dependency("invoice_snapshot_missing"))?;
    let document_number = header
        .document_number
        .clone()
        .ok_or_else(|| ReceivableError::dependency("invoice_number_missing"))?;

    // Due date + early-discount pair frozen at issue on the schedule row.
    let schedule = rows::get_schedule(tx, &header.header_id)
        .await?
        .ok_or_else(|| ReceivableError::dependency("schedule_missing"))?;

    // Control account through the role mapping — no name heuristics.
    let control_account_id =
        account_roles::resolve_account(tx, book_id, AccountRole::ArControl, Some(&header.currency))
            .await?
            .ok_or_else(|| {
                ReceivableError::dependency(format!("role_unmapped:AR_CONTROL:{}", header.currency))
            })?;
    let control_account_number = account_number_of(tx, &control_account_id).await?;

    let open_item_id = digest::open_item_identity(&entity_id, &header.header_id);
    let item = OpenItem {
        open_item_id,
        entity_id,
        origin_header_id: header.header_id,
        party_id,
        book_id,
        document_number,
        currency: header.currency.clone(),
        // The invoice, with any income tax collected on it.
        original_amount: schedule.amount,
        posted_date,
        due_date: schedule.due_date,
        early_discount_percent: schedule.early_discount_percent,
        early_discount_before: schedule.early_discount_before,
        control_account_id,
        control_account_number,
        issue_journal_id: journal_id,
        snapshot_digest,
        lifecycle: OpenItemLifecycle::Open,
        dispute_state: DisputeState::None,
        dispute_reason: None,
        dispute_work_item_id: None,
        promised_date: None,
        promise_note: None,
        allocated_total: rust_decimal::Decimal::ZERO,
        open_amount: schedule.amount,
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
    Ok(Some((inserted.open_item_id, true)))
}

async fn materialize_credit_note(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    header: &DocumentHeader,
) -> Result<Option<(Uuid, bool)>, ReceivableError> {
    // A zero-gross credit note carries nothing to apply — the document
    // is legal under the C02 issue kernel, so materialization is a
    // no-op rather than a CHECK-constraint violation, same as the
    // zero-gross invoice path.
    if header.gross_total <= Decimal::ZERO {
        return Ok(None);
    }
    let entity_id = ctx.entity_id();
    let party_id = header
        .party_id
        .ok_or_else(|| ReceivableError::dependency("credit_party_missing"))?;
    let accounting_date = header
        .accounting_date
        .ok_or_else(|| ReceivableError::dependency("credit_posting_date_missing"))?;
    let source_ref = header.header_id.to_string();
    let settlement_id =
        digest::settlement_identity(&entity_id, SettlementKind::CreditNote.as_str(), &source_ref);
    let s = SettlementSource {
        settlement_id,
        entity_id,
        kind: SettlementKind::CreditNote,
        source_ref,
        party_id,
        book_id: header.book_id,
        currency: header.currency.clone(),
        declared_total: header.gross_total,
        allocated_total: rust_decimal::Decimal::ZERO,
        residual: header.gross_total,
        accounting_date,
        journal_id: header.journal_id,
        lifecycle: SettlementLifecycle::Open,
        created_command_id: inv.command_id,
        created_at: None,
        row_version: 1,
    };
    match rows::insert_settlement(tx, &s).await? {
        Some(inserted) => Ok(Some((inserted.settlement_id, true))),
        None => Ok(Some((settlement_id, false))),
    }
}
