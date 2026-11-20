//! Draft lifecycle handlers (§10.4): drafts carry a temporary reference
//! (`DRAFT-*`), optimistic version checks, and no ledger effect; update
//! replaces the editable fields; discard is the only hard-delete path
//! (never on issued documents).

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::uow::Invocation;
use crate::finance::sales::deliveries::{self, DeliveryOutcome};
use crate::finance::sales::rows as sales_rows;
use crate::finance::sales::types::InvoiceDeliverySpec;

use super::calc::{calculate, CalcInput, CalcLineInput, CalculatedDocument, DocDiscount};
use super::corrections::insert_draft_line;
use super::digest;
use super::error::DocumentError;
use super::rows;
use super::types::*;

/// `commercial.document.draft` — create the DRAFT header + its lines.
/// The header id derives deterministically from
/// (entity, kind, idempotency key) so a retry names the same draft.
pub async fn create_draft(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &DraftSpec,
) -> Result<DocumentHeader, DocumentError> {
    let entity_id = ctx.entity_id();
    let resolved_party = rows::resolve_party_alias(tx, spec.party_id).await?;
    let aliased;
    let spec = if resolved_party != spec.party_id {
        aliased = DraftSpec {
            party_id: resolved_party,
            ..spec.clone()
        };
        &aliased
    } else {
        spec
    };
    if spec.lines.is_empty() {
        return Err(DocumentError::forbidden("draft_requires_lines"));
    }
    if spec.kind.is_correction()
        && spec.original_header_id.is_none()
        && spec
            .independent_credit_reason
            .as_deref()
            .map(str::trim)
            .map(str::is_empty)
            .unwrap_or(true)
    {
        return Err(DocumentError::forbidden("independent_reason_required"));
    }
    // A referenced original must exist, be issued, and belong here.
    if let Some(original_id) = spec.original_header_id {
        let original = rows::get_header(tx, &entity_id, &original_id)
            .await?
            .ok_or_else(|| DocumentError::not_found("document", original_id))?;
        if original.status != DocumentStatus::Issued {
            return Err(DocumentError::forbidden("original_not_issued"));
        }
        if !original.kind.correctable() || original.kind.correction_kind() != Some(spec.kind) {
            return Err(DocumentError::forbidden("correction_kind_mismatch"));
        }
    }
    // Series pin (when supplied) must be a real series of this kind.
    if let Some(sid) = spec.series_id {
        let series = rows::get_series(tx, &entity_id, &sid)
            .await?
            .ok_or_else(|| DocumentError::not_found("series", sid))?;
        if series.kind != spec.kind {
            return Err(DocumentError::forbidden("series_kind_mismatch"));
        }
    }
    let header_id = digest::document_identity(
        &entity_id,
        spec.kind.as_str(),
        &inv.envelope.idempotency_key,
    );
    // Idempotent create: a replay inside a fresh tx finds the draft.
    if let Some(existing) = rows::get_header(tx, &entity_id, &header_id).await? {
        if existing.status != DocumentStatus::Draft {
            return Err(DocumentError::forbidden("draft_replay_after_issue"));
        }
        return Ok(existing);
    }
    rows::insert_header_draft(
        tx,
        &entity_id,
        &header_id,
        spec,
        &inv.command_id,
        ctx.principal().kind_str(),
        &ctx.principal().id(),
    )
    .await?;
    for (i, ls) in spec.lines.iter().enumerate() {
        insert_draft_line(tx, &entity_id, &header_id, i as i32 + 1, ls).await?;
    }
    rows::get_header(tx, &entity_id, &header_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("draft_after_insert"))
}

/// `commercial.document.update` — patch editable fields + optionally
/// replace the whole line set, under the optimistic version gate.
pub async fn update_draft(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    spec: &UpdateDraftSpec,
) -> Result<DocumentHeader, DocumentError> {
    let entity_id = ctx.entity_id();
    let mut header = rows::get_header_for_update(tx, &entity_id, &spec.header_id)
        .await?
        .ok_or_else(|| DocumentError::not_found("document", spec.header_id))?;
    if header.status != DocumentStatus::Draft {
        return Err(DocumentError::forbidden(format!(
            "document_not_draft:{}",
            header.status.as_str()
        )));
    }
    if header.row_version != spec.expected_version {
        return Err(DocumentError::version_conflict("document", spec.header_id));
    }

    if let Some(v) = spec.party_id {
        header.party_id = Some(rows::resolve_party_alias(tx, v).await?);
    }
    if let Some(v) = spec.series_id {
        header.series_id = Some(v);
    }
    if let Some(v) = spec.currency.clone() {
        header.currency = v;
    }
    if let Some(v) = spec.payment_terms_id {
        header.payment_terms_id = v;
    }
    if let Some(v) = spec.due_date {
        header.due_date = v;
    }
    if let Some(v) = spec.independent_credit_reason.clone() {
        header.independent_credit_reason = v;
    }
    if let Some(v) = spec.doc_discount_percent.clone() {
        header.doc_discount_percent = v
            .map(|s| {
                s.parse()
                    .map_err(|_| DocumentError::forbidden("doc_discount_malformed"))
            })
            .transpose()?;
    }
    if let Some(v) = spec.doc_discount_amount.clone() {
        header.doc_discount_amount = v
            .map(|s| {
                s.parse()
                    .map_err(|_| DocumentError::forbidden("doc_discount_malformed"))
            })
            .transpose()?;
    }
    if header.doc_discount_percent.is_some() && header.doc_discount_amount.is_some() {
        return Err(DocumentError::forbidden("doc_discount_exclusive"));
    }
    if let Some(v) = spec.memo.clone() {
        header.memo = v;
    }
    rows::update_draft_header(tx, &entity_id, &header, spec.expected_version).await?;
    if let Some(lines) = &spec.lines {
        rows::replace_lines(tx, &header.header_id).await?;
        for (i, ls) in lines.iter().enumerate() {
            insert_draft_line(tx, &entity_id, &header.header_id, i as i32 + 1, ls).await?;
        }
    }
    rows::get_header(tx, &entity_id, &spec.header_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("draft_after_update"))
}

/// `commercial.document.discard` — the only removal path; drafts only.
pub async fn discard_draft(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    spec: &DiscardSpec,
) -> Result<(), DocumentError> {
    let entity_id = ctx.entity_id();
    rows::delete_draft(tx, &entity_id, &spec.header_id, spec.expected_version).await
}

/// What a fulfil call wrote: the fulfilment row and, when the call delivered
/// stock, the delivery.
pub struct FulfillOutcome {
    pub fulfillment: DocumentFulfillment,
    pub delivery: Option<DeliveryOutcome>,
}

/// The fulfilment state of an invoice with stock lines, derived from its stock
/// lines as (invoiced quantity, delivered quantity gross of returns): not
/// started when nothing has been delivered, fulfilled when every line is
/// delivered in full, partial otherwise. Gross quantities never fall, so the
/// state never moves backwards.
pub fn derive_fulfillment(progress: &[(Decimal, Decimal)]) -> FulfillmentState {
    if progress.iter().all(|(_, delivered)| delivered.is_zero()) {
        FulfillmentState::NotStarted
    } else if progress
        .iter()
        .all(|(quantity, delivered)| delivered >= quantity)
    {
        FulfillmentState::Fulfilled
    } else {
        FulfillmentState::Partial
    }
}

/// `commercial.document.fulfill` — the fulfillment axis: NOT_STARTED →
/// PARTIAL/FULFILLED, or CANCELLED (all terminal enforced by guard). For an
/// invoice with stock-linked lines the call delivers the named lines from a
/// warehouse (issuing stock and posting cost of goods sold through the delivery
/// path of a sales order, sourced from the invoice) and the state is derived
/// from what has been delivered.
pub async fn fulfill(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &FulfillSpec,
) -> Result<FulfillOutcome, DocumentError> {
    let entity_id = ctx.entity_id();
    // The header must exist and be issued — fulfillment never touches a
    // draft or voided document.
    let header = rows::get_header(tx, &entity_id, &spec.header_id)
        .await?
        .ok_or_else(|| DocumentError::not_found("document", spec.header_id))?;
    if header.status != DocumentStatus::Issued {
        return Err(DocumentError::forbidden(format!(
            "document_not_issued:{}",
            header.status.as_str()
        )));
    }
    let f = rows::get_fulfillment_for_update(tx, &entity_id, &spec.header_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("fulfillment_missing"))?;
    if matches!(
        f.state,
        FulfillmentState::Fulfilled | FulfillmentState::Cancelled
    ) {
        return Err(DocumentError::forbidden("fulfillment_terminal"));
    }
    if f.row_version != spec.expected_fulfillment_version {
        return Err(DocumentError::version_conflict(
            "fulfillment",
            spec.header_id,
        ));
    }
    let stock = if header.kind == DocumentKind::Invoice {
        sales_rows::invoice_stock_lines(tx, &entity_id, &spec.header_id).await?
    } else {
        Vec::new()
    };
    if stock.is_empty() {
        if !spec.lines.is_empty() {
            return Err(DocumentError::forbidden("document_has_no_stock_lines"));
        }
        let qty = spec.quantity_fulfilled.max(Decimal::ZERO);
        rows::update_fulfillment(tx, &f, spec.state, &qty, &inv.command_id).await?;
        return Ok(FulfillOutcome {
            fulfillment: reread_fulfillment(tx, &entity_id, &spec.header_id).await?,
            delivery: None,
        });
    }

    // Stock leaves, so the caller needs what an inventory issue needs, in
    // addition to the draft capability the command boundary checked.
    if ![
        capability::BILL_POST,
        capability::INVOICE_ISSUE,
        capability::JOURNAL_POST,
    ]
    .iter()
    .any(|cap| ctx.has_capability(cap))
    {
        return Err(DocumentError::forbidden("capability:inventory:issue"));
    }
    if spec.lines.is_empty() {
        return Err(DocumentError::forbidden("stock_lines_require_delivery"));
    }
    let planned = deliveries::plan_invoice_delivery(&stock, &spec.lines)?;
    let progress = deliveries::invoice_progress(&stock, &planned);
    let state = derive_fulfillment(&progress);
    if spec.state != state {
        return Err(DocumentError::forbidden(format!(
            "fulfillment_state_mismatch:{}",
            state.as_str()
        )));
    }
    let quantity: Decimal = progress.iter().map(|(_, delivered)| *delivered).sum();
    let warehouse_id = spec
        .warehouse_id
        .ok_or_else(|| DocumentError::forbidden("warehouse_required"))?;
    let delivery_date = spec
        .delivery_date
        .ok_or_else(|| DocumentError::forbidden("delivery_date_required"))?;
    // A book named by the caller is the entity's own or it is not found, as for
    // any other id, before it is compared with the invoice's.
    if let Some(declared) = spec.book_id {
        match crate::finance::context::books::get_book(tx, declared).await? {
            Some(book) if book.entity_id == entity_id => {}
            _ => return Err(DocumentError::not_found("books", declared)),
        }
    }
    let book_id = match (spec.book_id, header.book_id) {
        (Some(declared), Some(own)) if declared != own => {
            return Err(DocumentError::forbidden("book_mismatch"));
        }
        (declared, own) => declared
            .or(own)
            .ok_or_else(|| DocumentError::forbidden("book_required"))?,
    };
    let party_id = header
        .party_id
        .ok_or_else(|| DocumentError::dependency("invoice_without_party"))?;
    let document_number = header
        .document_number
        .clone()
        .ok_or_else(|| DocumentError::dependency("invoice_without_number"))?;
    let delivery = deliveries::record_for_invoice(
        tx,
        ctx,
        inv,
        &InvoiceDeliverySpec {
            header_id: spec.header_id,
            party_id,
            document_number,
            book_id,
            delivery_date,
            warehouse_id,
            location_id: spec.location_id,
        },
        &planned,
    )
    .await?;
    rows::update_fulfillment(tx, &f, state, &quantity, &inv.command_id).await?;
    Ok(FulfillOutcome {
        fulfillment: reread_fulfillment(tx, &entity_id, &spec.header_id).await?,
        delivery: Some(delivery),
    })
}

async fn reread_fulfillment(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<DocumentFulfillment, DocumentError> {
    rows::get_fulfillment_for_update(tx, entity_id, header_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("fulfillment_missing"))
}

/// The read-only preview — the shared calculator over the draft's
/// current inputs (the same numbers `issue` would freeze). No command,
/// no writes.
pub async fn preview(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    header_id: &Uuid,
) -> Result<CalculatedDocument, DocumentError> {
    let entity_id = ctx.entity_id();
    let header = rows::get_header(tx, &entity_id, header_id)
        .await?
        .ok_or_else(|| DocumentError::not_found("document", *header_id))?;
    let lines = rows::list_lines(tx, header_id).await?;
    let mut inputs = Vec::with_capacity(lines.len());
    for line in &lines {
        let tax_code = match &line.tax_code {
            Some(code) => Some(
                super::tax::load_tax_code(tx, code)
                    .await?
                    .ok_or_else(|| DocumentError::dependency(format!("tax_code_missing:{code}")))?,
            ),
            None => None,
        };
        inputs.push(CalcLineInput {
            line_key: line.line_id.to_string(),
            quantity: line.quantity,
            unit_price: line.unit_price,
            discount_percent: line.discount_percent,
            tax_code,
            tax_mode: line.tax_mode,
        });
    }
    let doc_discount = match (header.doc_discount_percent, header.doc_discount_amount) {
        (Some(p), _) => Some(DocDiscount::Percent(p)),
        (None, Some(a)) => Some(DocDiscount::Amount(a)),
        (None, None) => None,
    };
    calculate(&CalcInput {
        lines: inputs,
        doc_discount,
    })
}
