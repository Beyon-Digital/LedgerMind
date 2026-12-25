//! Bounded quote → invoice conversion (§25 C03 "order-to-invoice"): one
//! issued quote drafts exactly one invoice — `ar_document_conversions`
//! binds the pair by natural key so a retried or repeated conversion
//! returns the same draft instead of minting duplicates. The invoice
//! drafts through C02's own `create_draft`/`insert_draft_line` (same
//! calculator, same temp-ref) and issues through the normal C02 command;
//! its open item then materializes at issue like any invoice.

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::uow::Invocation;
use crate::finance::commercial::documents::determine::TaxCarry;
use crate::finance::commercial::documents::draft_tax;
use crate::finance::commercial::documents::drafts;
use crate::finance::commercial::documents::rows as doc_rows;
use crate::finance::commercial::documents::tax_registration;
use crate::finance::commercial::documents::types::{
    DocumentKind, DocumentStatus, DraftLineSpec, DraftSpec, HeaderTaxIntent, LineTaxIntent,
    TaxChoiceSpec, TaxSource,
};

use super::error::ReceivableError;
use super::rows;
use super::types::*;

pub struct ConversionOutcome {
    pub conversion_id: Uuid,
    pub quote_header_id: Uuid,
    pub invoice_header_id: Uuid,
    /// `false` when the quote was already bound — the existing invoice
    /// came back instead of a new draft.
    pub created: bool,
}

/// `receivables.quote.convert` handler.
pub async fn convert_quote(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    inv: &Invocation,
    spec: &ConvertQuoteSpec,
) -> Result<ConversionOutcome, ReceivableError> {
    let entity_id = ctx.entity_id();
    let quote = doc_rows::get_header_for_update(tx, &entity_id, &spec.quote_header_id)
        .await?
        .ok_or_else(|| ReceivableError::not_found("commercial_headers_v2", spec.quote_header_id))?;
    if quote.kind != DocumentKind::Quote {
        return Err(ReceivableError::forbidden(format!(
            "not_a_quote:{}",
            quote.kind.as_str()
        )));
    }
    if quote.status != DocumentStatus::Issued {
        return Err(ReceivableError::forbidden(format!(
            "quote_not_issued:{}",
            quote.status.as_str()
        )));
    }

    // The bound row is the conversion contract — one quote, one invoice.
    if let Some(existing) =
        rows::get_conversion_by_quote(tx, &entity_id, &spec.quote_header_id).await?
    {
        return Ok(ConversionOutcome {
            conversion_id: existing.conversion_id,
            quote_header_id: existing.quote_header_id,
            invoice_header_id: existing.invoice_header_id,
            created: false,
        });
    }

    let quote_number = quote
        .document_number
        .clone()
        .unwrap_or_else(|| quote.temporary_ref.clone());

    // Lines copy the quote's frozen rows — source_line_ref carries the
    // provenance pointer back to the quote line (§10.2). Under a determining
    // registration only a choice a person made travels with the line (an
    // override or manual choice, or a legacy line's code), with the reason it
    // was given and a label naming the quote line for a choice that has none;
    // every line that determination settled is left automatic, so the invoice
    // is determined again on its own facts (requirement 2.11.1). With no
    // determining registration the quote's code is used exactly as before
    // (requirement 1.2).
    let engaged = draft_tax::is_engaged(tx, entity_id)
        .await
        .map_err(ReceivableError::from)?;
    let quote_lines = doc_rows::list_lines(tx, &quote.header_id)
        .await
        .map_err(ReceivableError::from)?;
    let lines = quote_lines
        .iter()
        .map(|l| {
            let person_choice =
                matches!(l.tax_source, Some(TaxSource::Override | TaxSource::Manual));
            let carries = !engaged || person_choice || l.tax_source.is_none();
            DraftLineSpec {
                catalog_item_id: l.catalog_item_id,
                description: l.description.clone(),
                quantity: l.quantity.to_string(),
                unit_price: l.unit_price.to_string(),
                uom_code: l.uom_code.clone(),
                discount_percent: Some(l.discount_percent.to_string()),
                tax_code: l.tax_code.clone().filter(|_| carries),
                tax_mode: l.tax_mode,
                account_id: l.account_id,
                dimension_set_id: l.dimension_set_id,
                source_line_ref: Some(l.line_id.to_string()),
                tax: LineTaxIntent {
                    choice: (carries && l.tax_code.is_none() && person_choice)
                        .then_some(TaxChoiceSpec::NoTax),
                    reason: l.tax_reason.clone().filter(|_| carries),
                    carry: Some(TaxCarry::Source {
                        label: format!("Kept from quote {quote_number} line {}", l.ordinal),
                    }),
                    itc_override: None,
                    hsn_sac: None,
                    supplier_invoice: None,
                },
            }
        })
        .collect::<Vec<_>>();

    // The invoice is the same GSTIN's as the quote.
    let registration = tax_registration::carried(tx, &quote, &quote_lines)
        .await
        .map_err(ReceivableError::from)?;
    let draft = DraftSpec {
        kind: DocumentKind::Invoice,
        party_id: quote
            .party_id
            .ok_or_else(|| ReceivableError::dependency("quote_party_missing"))?,
        book_id: quote
            .book_id
            .ok_or_else(|| ReceivableError::dependency("quote_book_missing"))?,
        series_id: None, // the invoice's own series resolves at issue
        currency: quote.currency.clone(),
        payment_terms_id: quote.payment_terms_id,
        due_date: quote.due_date,
        doc_discount_percent: quote.doc_discount_percent.map(|d| d.to_string()),
        doc_discount_amount: quote.doc_discount_amount.map(|d| d.to_string()),
        original_header_id: None,
        independent_credit_reason: None,
        memo: format!("Converted from quote {quote_number}"),
        source_channel: "ASYNC".into(), // internal derivation channel
        lines,
        tax: HeaderTaxIntent {
            registration,
            ..HeaderTaxIntent::default()
        },
    };
    let invoice = drafts::create_draft(tx, ctx, inv, &draft)
        .await
        .map_err(ReceivableError::from)?;

    let conversion_id = rows::insert_conversion(
        tx,
        &entity_id,
        &quote.header_id,
        &invoice.header_id,
        &inv.command_id,
    )
    .await?;

    Ok(ConversionOutcome {
        conversion_id,
        quote_header_id: quote.header_id,
        invoice_header_id: invoice.header_id,
        created: true,
    })
}
