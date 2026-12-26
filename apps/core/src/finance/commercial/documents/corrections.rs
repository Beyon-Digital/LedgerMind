//! Post-issue corrections (§10.4): void preserves the number and posts
//! the mirrored reversal journal; correction documents are new DRAFTs
//! bound to the original (or carrying an explicit independent reason);
//! cancel-and-replace is void + replacement draft + write-once
//! `corrected_by` in one transaction.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::tax::types::TaxDirection;

use super::digest;
use super::draft_tax::{HeaderTax, LineSettlement, TaxDoc};
use super::drafts;
use super::error::DocumentError;
use super::posting;
use super::rows;
use super::types::*;
use super::withholding;

pub struct VoidOutcome {
    pub header_id: Uuid,
    pub void_journal_id: Option<Uuid>,
    pub void_journal_number: Option<String>,
}

/// `commercial.document.void` — ISSUED → VOID with the mirrored journal
/// committed atomically when the original posted. The document number is
/// never reused (the counter only advances; the row preserves it).
pub async fn void_document(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &VoidSpec,
    corrected_by: Option<&Uuid>,
) -> Result<VoidOutcome, DocumentError> {
    let entity_id = ctx.entity_id();
    let header = rows::get_header_for_update(tx, &entity_id, &spec.header_id)
        .await?
        .ok_or_else(|| DocumentError::not_found("document", spec.header_id))?;
    if header.status != DocumentStatus::Issued {
        return Err(DocumentError::forbidden(format!(
            "document_not_issued:{}",
            header.status.as_str()
        )));
    }
    if header.row_version != spec.expected_version {
        return Err(DocumentError::version_conflict("document", spec.header_id));
    }
    if spec.reason.trim().is_empty() {
        return Err(DocumentError::forbidden("void_requires_reason"));
    }
    // A bill in an exported payment file may already be being paid. Other
    // documents have no payable, so the check finds nothing.
    if let Some(reason) =
        crate::finance::payment_runs::guard::void_blocked(tx, entity_id, header.header_id)
            .await
            .map_err(DocumentError::storage)?
    {
        return Err(DocumentError::forbidden(reason));
    }

    // Void is an irreversible posting op — a bound approval is verified
    // and consumed the same way as on issue.
    if let Some(approval_id) = spec.approval_id {
        let mut intent_envelope = inv.envelope.clone();
        intent_envelope.approval_id = None;
        let bound = intent_envelope.payload_digest();
        let observed = crate::finance::workflow::types::ObservedFacts {
            source_version: Some(header.row_version),
            beneficiary_revision: None,
        };
        let approval_row = crate::finance::workflow::approval::verify_binding(
            tx,
            ctx,
            inv,
            &approval_id,
            &bound,
            &observed,
        )
        .await
        .map_err(DocumentError::from)?;
        crate::finance::workflow::approval::consume_binding(tx, ctx, inv, &approval_row)
            .await
            .map_err(DocumentError::from)?;
    }

    let (void_journal_id, void_journal_number) = if let Some(jid) = header.journal_id {
        let mirror = posting::load_journal_mirror(tx, &jid).await?;
        if mirror.is_empty() {
            return Err(DocumentError::dependency(format!(
                "journal_lines_missing:{jid}"
            )));
        }
        let description = format!(
            "Void of {} {} (document {})",
            header.kind.as_str(),
            header.document_number.clone().unwrap_or_default(),
            header.header_id
        );
        if let Some(declared) = spec.book_id {
            if header.book_id != Some(declared) {
                return Err(DocumentError::forbidden("book_mismatch"));
            }
        }
        let book = header
            .book_id
            .ok_or_else(|| DocumentError::dependency("void_book_missing"))?;
        let (vjid, vjnum) = posting::commit_journal(
            tx,
            inv,
            book,
            &spec.accounting_date,
            &description,
            mirror,
            "void-journal",
        )
        .await?;
        (Some(vjid), Some(vjnum))
    } else {
        (None, None)
    };

    rows::mark_void(
        tx,
        &header.header_id,
        &entity_id,
        &inv.command_id,
        void_journal_id.as_ref(),
        &spec.reason,
        corrected_by,
    )
    .await?;
    // The reversed journal settles the ledger side; the due schedule must
    // leave OPEN too or the voided amount stays collectible.
    rows::cancel_schedules(tx, &entity_id, &header.header_id).await?;

    // AR coordination — the receivable footprint collapses in the same
    // transaction: standing allocations reverse (consumed money frees
    // back), the residual absorbs through VOID_ABSORB, and the open
    // item / credit settlement terminalizes. Without this a receipt
    // could still apply against an invoice whose journal is reversed.
    if crate::finance::receivables::materializes(header.kind) {
        crate::finance::receivables::on_document_voided(tx, ctx, inv, &header, spec)
            .await
            .map_err(DocumentError::from)?;
    }
    // Income tax the document withheld is no longer owed.
    withholding::on_voided(tx, ctx, inv, &header, &spec.accounting_date).await?;

    Ok(VoidOutcome {
        header_id: header.header_id,
        void_journal_id,
        void_journal_number,
    })
}

/// `commercial.document.correct` — creates the correction DRAFT
/// (CREDIT_NOTE for receivable, DEBIT_NOTE for payable) bound to the
/// issued original, or standing alone behind an explicit
/// `independent_credit_reason` (§10.4 — a credit note must reference the
/// original or carry the independent reason). Lines default to the
/// original's when `spec.lines` is empty.
pub async fn create_correction_draft(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CorrectSpec,
) -> Result<DocumentHeader, DocumentError> {
    let entity_id = ctx.entity_id();

    let (kind, party_id, book_id, currency) = if let Some(original_id) = spec.original_header_id {
        let original = rows::get_header_for_update(tx, &entity_id, &original_id)
            .await?
            .ok_or_else(|| DocumentError::not_found("document", original_id))?;
        if original.status != DocumentStatus::Issued {
            return Err(DocumentError::forbidden(format!(
                "original_not_issued:{}",
                original.status.as_str()
            )));
        }
        if let Some(v) = spec.expected_original_version {
            if v != original.row_version {
                return Err(DocumentError::version_conflict("document", original_id));
            }
        }
        let kind = original
            .kind
            .correction_kind()
            .ok_or_else(|| DocumentError::forbidden("kind_not_correctable"))?;
        (
            kind,
            original.party_id,
            original.book_id,
            original.currency.clone(),
        )
    } else {
        // Independent credit/debit — kind is caller-specified.
        let kind = spec
            .correction_kind
            .filter(|k| k.is_correction())
            .ok_or_else(|| DocumentError::forbidden("correction_kind_required"))?;
        let party = spec
            .party_id
            .ok_or_else(|| DocumentError::forbidden("party_required"))?;
        let book = spec
            .book_id
            .ok_or_else(|| DocumentError::forbidden("book_required"))?;
        let currency = spec
            .currency
            .clone()
            .ok_or_else(|| DocumentError::forbidden("currency_required"))?;
        if spec
            .reason
            .as_deref()
            .map(str::trim)
            .map(str::is_empty)
            .unwrap_or(true)
        {
            return Err(DocumentError::forbidden("independent_reason_required"));
        }
        (kind, Some(party), Some(book), currency)
    };

    let header_id = digest::document_identity(
        &entity_id,
        kind.as_str(),
        &format!("{}:correct", inv.envelope.idempotency_key),
    );
    let draft = DraftSpec {
        kind,
        party_id: party_id.ok_or_else(|| DocumentError::forbidden("party_required"))?,
        book_id: book_id.ok_or_else(|| DocumentError::forbidden("book_required"))?,
        series_id: spec.series_id,
        currency,
        payment_terms_id: None,
        due_date: None,
        doc_discount_percent: None,
        doc_discount_amount: None,
        original_header_id: spec.original_header_id,
        independent_credit_reason: spec.reason.clone(),
        memo: spec.memo.clone().unwrap_or_default(),
        source_channel: spec.source_channel.clone().unwrap_or_else(|| "API".into()),
        lines: spec.lines.clone().unwrap_or_default(),
        tax: HeaderTaxIntent::default(),
    };
    // The correction drafts and issues in this one command, so the date it
    // issues on is the date its tax is worked out for (requirement 1.8).
    let header_tax = HeaderTax::on(&spec.issue_date.unwrap_or(spec.accounting_date));
    rows::insert_header_draft(
        tx,
        &entity_id,
        &header_id,
        &draft,
        &header_tax.detail(),
        &inv.command_id,
        ctx.principal().kind_str(),
        &ctx.principal().id(),
    )
    .await?;

    // Default lines: copy the original's when none supplied.
    let line_specs: Vec<DraftLineSpec> = match spec.lines.clone() {
        Some(v) if !v.is_empty() => v,
        _ => {
            let Some(original_id) = spec.original_header_id else {
                return Err(DocumentError::forbidden("correction_requires_lines"));
            };
            let orig_lines = rows::list_lines(tx, &original_id).await?;
            orig_lines
                .iter()
                .map(|l| DraftLineSpec {
                    catalog_item_id: l.catalog_item_id,
                    description: l.description.clone(),
                    quantity: l.quantity.to_string(),
                    unit_price: l.unit_price.to_string(),
                    uom_code: l.uom_code.clone(),
                    discount_percent: Some(l.discount_percent.to_string()),
                    tax_code: l.tax_code.clone(),
                    tax_mode: l.tax_mode,
                    account_id: l.account_id,
                    dimension_set_id: l.dimension_set_id,
                    source_line_ref: Some(l.line_id.to_string()),
                    tax: LineTaxIntent {
                        hsn_sac: super::input_credit::stored_code(l),
                        ..LineTaxIntent::default()
                    },
                })
                .collect()
        }
    };
    drafts::write_lines(
        tx,
        ctx,
        &TaxDoc {
            header_id,
            kind,
            party_id: Some(draft.party_id),
            original_header_id: spec.original_header_id,
            series_id: spec.series_id,
            tax: &header_tax,
        },
        &line_specs,
    )
    .await?;

    rows::get_header(tx, &entity_id, &header_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("correction_draft_missing"))
}

/// The calculator's line for one draft line, with the tax code its
/// settlement chose loaded the way its source and the document's direction
/// say it posts (requirements 2.9, 6.3, 6.7).
#[allow(clippy::too_many_arguments)]
pub async fn compute_line(
    tx: &DatabaseTransaction,
    ordinal: i32,
    quantity: Decimal,
    unit_price: Decimal,
    discount_percent: Decimal,
    tax_mode: Option<crate::tax::types::TaxMode>,
    settlement: &LineSettlement,
    direction: TaxDirection,
) -> Result<super::calc::CalculatedLine, DocumentError> {
    let tax_code = match &settlement.settled.code {
        Some(code) => Some(
            super::tax::load_tax_code_settled(
                tx,
                code,
                Some(settlement.settled.source),
                direction,
                settlement.original_line_id,
            )
            .await?
            .ok_or_else(|| DocumentError::dependency(format!("tax_code_missing:{code}")))?,
        ),
        None => None,
    };
    let calc = super::calc::calculate(&super::calc::CalcInput {
        lines: vec![super::calc::CalcLineInput {
            line_key: ordinal.to_string(),
            quantity,
            unit_price,
            discount_percent,
            // A mode is a line's override of its code's own; a line that is
            // left with no code (a re-settled line may be) has none.
            tax_mode: tax_code.as_ref().and(tax_mode),
            tax_code,
        }],
        doc_discount: None,
    })?;
    calc.lines
        .into_iter()
        .next()
        .ok_or_else(|| DocumentError::dependency("calc_line_missing"))
}

/// Insert one draft line computing its full column set through the
/// shared calculator (drafts store the preview-computed columns; issue
/// recomputes the same values). `settlement` says how the line's tax was
/// settled.
pub async fn insert_draft_line(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    ordinal: i32,
    spec: &DraftLineSpec,
    settlement: &LineSettlement,
    direction: TaxDirection,
) -> Result<Uuid, DocumentError> {
    let quantity: Decimal = spec
        .quantity
        .parse()
        .map_err(|_| DocumentError::forbidden("quantity_malformed"))?;
    let unit_price: Decimal = spec
        .unit_price
        .parse()
        .map_err(|_| DocumentError::forbidden("unit_price_malformed"))?;
    let discount_percent: Decimal = spec
        .discount_percent
        .as_deref()
        .map(|v| v.parse())
        .transpose()
        .map_err(|_| DocumentError::forbidden("discount_malformed"))?
        .unwrap_or(Decimal::ZERO);
    let cl = compute_line(
        tx,
        ordinal,
        quantity,
        unit_price,
        discount_percent,
        spec.tax_mode,
        settlement,
        direction,
    )
    .await?;
    rows::insert_line(
        tx,
        entity_id,
        header_id,
        ordinal,
        spec,
        settlement,
        &cl,
        &quantity,
        &unit_price,
        &discount_percent,
    )
    .await
}

/// `commercial.document.cancel_replace` — voids the issued original and
/// drafts its replacement in one transaction; the original keeps its
/// number and gains the write-once `corrected_by` pointer.
pub struct CancelReplaceOutcome {
    pub voided: VoidOutcome,
    pub replacement: DocumentHeader,
    pub replacement_issue: super::issue::IssueOutcome,
}

/// `commercial.document.cancel_replace` — voids the issued original and
/// creates + issues its replacement in one transaction; the original
/// keeps its number and gains the write-once `corrected_by` pointer.
pub async fn cancel_replace(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &CancelReplaceSpec,
) -> Result<CancelReplaceOutcome, DocumentError> {
    // The replacement id is derivable before either write (identity
    // digests are pure), so the void UPDATE carries the stamp directly.
    let original_pre = rows::get_header(tx, &ctx.entity_id(), &spec.original_document_id)
        .await?
        .ok_or_else(|| DocumentError::not_found("document", spec.original_document_id))?;
    let entity_id = ctx.entity_id();
    let replacement_id = digest::document_identity(
        &entity_id,
        original_pre.kind.as_str(),
        &format!("{}:replacement", inv.envelope.idempotency_key),
    );
    // The replacement header row lands BEFORE the void: `corrected_by_-
    // header_id` is an FK and the pointer must reference a live row.
    let draft = DraftSpec {
        kind: original_pre.kind,
        party_id: original_pre
            .party_id
            .ok_or_else(|| DocumentError::dependency("original_party_missing"))?,
        book_id: original_pre
            .book_id
            .ok_or_else(|| DocumentError::dependency("original_book_missing"))?,
        series_id: original_pre.series_id,
        currency: original_pre.currency.clone(),
        payment_terms_id: original_pre.payment_terms_id,
        due_date: spec.due_date.or(original_pre.due_date),
        doc_discount_percent: original_pre.doc_discount_percent.map(|d| d.to_string()),
        doc_discount_amount: original_pre.doc_discount_amount.map(|d| d.to_string()),
        original_header_id: Some(original_pre.header_id),
        independent_credit_reason: None,
        memo: spec
            .memo
            .clone()
            .unwrap_or_else(|| original_pre.memo.clone()),
        source_channel: original_pre.source_channel.clone(),
        lines: Vec::new(),
        tax: HeaderTaxIntent::default(),
    };
    // The replacement issues in this one command, on the accounting date, and
    // withholds or collects under the section the original named.
    let original_tax = HeaderTax::from_detail(&original_pre.detail);
    let header_tax = HeaderTax {
        withholding: original_tax.withholding,
        collection: original_tax.collection,
        ..HeaderTax::on(&spec.accounting_date)
    };
    rows::insert_header_draft(
        tx,
        &entity_id,
        &replacement_id,
        &draft,
        &header_tax.detail(),
        &inv.command_id,
        ctx.principal().kind_str(),
        &ctx.principal().id(),
    )
    .await?;
    let voided = void_document(
        tx,
        ctx,
        inv,
        &VoidSpec {
            header_id: spec.original_document_id,
            expected_version: spec.expected_original_version,
            reason: spec.void_reason.clone(),
            accounting_date: spec.accounting_date,
            book_id: spec.book_id,
            approval_id: spec.approval_id,
        },
        Some(&replacement_id),
    )
    .await?;

    let original = rows::get_header(tx, &ctx.entity_id(), &spec.original_document_id)
        .await?
        .ok_or_else(|| DocumentError::not_found("document", spec.original_document_id))?;
    let header_id = replacement_id;
    let line_specs: Vec<DraftLineSpec> = match spec.lines.clone() {
        Some(v) if !v.is_empty() => v,
        _ => {
            let orig_lines = rows::list_lines(tx, &original.header_id).await?;
            orig_lines
                .iter()
                .map(|l| DraftLineSpec {
                    catalog_item_id: l.catalog_item_id,
                    description: l.description.clone(),
                    quantity: l.quantity.to_string(),
                    unit_price: l.unit_price.to_string(),
                    uom_code: l.uom_code.clone(),
                    discount_percent: Some(l.discount_percent.to_string()),
                    tax_code: l.tax_code.clone(),
                    tax_mode: l.tax_mode,
                    account_id: l.account_id,
                    dimension_set_id: l.dimension_set_id,
                    source_line_ref: Some(l.line_id.to_string()),
                    tax: LineTaxIntent {
                        hsn_sac: super::input_credit::stored_code(l),
                        ..LineTaxIntent::default()
                    },
                })
                .collect()
        }
    };
    drafts::write_lines(
        tx,
        ctx,
        &TaxDoc {
            header_id,
            kind: draft.kind,
            party_id: Some(draft.party_id),
            original_header_id: Some(original.header_id),
            series_id: draft.series_id,
            tax: &header_tax,
        },
        &line_specs,
    )
    .await?;

    // The replacement issues in the same transaction — void+replace is
    // atomic, so a half-replacement can never commit.
    let issue_outcome = super::issue::issue_document(
        tx,
        ctx,
        inv,
        &IssueSpec {
            header_id,
            expected_version: 1,
            series_id: original.series_id,
            book_id: original.book_id,
            accounting_date: spec.accounting_date,
            issue_date: None,
            approval_id: spec.approval_id,
            rate_version_id: None,
        },
    )
    .await?;
    let replacement = rows::get_header(tx, &entity_id, &header_id)
        .await?
        .ok_or_else(|| DocumentError::dependency("replacement_missing"))?;
    Ok(CancelReplaceOutcome {
        voided,
        replacement,
        replacement_issue: issue_outcome,
    })
}
