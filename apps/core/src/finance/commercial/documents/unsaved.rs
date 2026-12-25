//! The tax of a one-line document that is not saved (`expense-credit`
//! requirements 3.1 and 3.2): what drafting and issuing this line now would
//! charge, claim and send to cost. It is settled, calculated and decided by the
//! functions the draft and the issue use, so the two cannot differ.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::context::AccountingDate;

use super::calc::{CalculatedLine, ChargeBasis};
use super::corrections::compute_line;
use super::draft_tax::{self, HeaderTax, LineInput, TaxDoc};
use super::error::DocumentError;
use super::input_credit::{self, LineCredit, Purchase, Split};
use super::types::*;

/// One line as it would issue.
pub struct UnsavedLine {
    pub calc: CalculatedLine,
    /// `None` when nothing is checked for it (`input_credit::for_document`).
    pub credit: Option<LineCredit>,
    pub split: Split,
}

/// Work out `spec`, the only line of a `kind` for a party, on a tax date.
pub async fn line(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    kind: DocumentKind,
    party_id: Uuid,
    date: &AccountingDate,
    spec: &DraftLineSpec,
) -> Result<UnsavedLine, DocumentError> {
    let (none, entity_id) = (Uuid::nil(), ctx.entity_id());
    let specs = std::slice::from_ref(spec);
    input_credit::check_overrides(&none, kind, specs, ctx.principal().kind_str())?;
    input_credit::check_codes(kind, specs)?;
    let tax = HeaderTax::on(date);
    let doc = TaxDoc {
        header_id: none,
        kind,
        party_id: Some(party_id),
        original_header_id: None,
        series_id: None,
        tax: &tax,
    };
    let settlement = draft_tax::for_draft(tx, ctx, &doc, &[LineInput::of_spec(1, spec)])
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| DocumentError::dependency("line_settlement_missing"))?;
    let number = |text: &str, why: &str| {
        text.parse::<Decimal>()
            .map_err(|_| DocumentError::forbidden(why))
    };
    let quantity = number(&spec.quantity, "quantity_malformed")?;
    let unit_price = number(&spec.unit_price, "unit_price_malformed")?;
    let discount = match &spec.discount_percent {
        Some(text) => number(text, "discount_malformed")?,
        None => Decimal::ZERO,
    };
    let calc = compute_line(
        tx,
        1,
        quantity,
        unit_price,
        discount,
        spec.tax_mode,
        &settlement,
        super::tax::direction_of(kind),
    )
    .await?;
    let line = DocumentLine {
        line_id: none,
        header_id: none,
        entity_id,
        ordinal: 1,
        description: spec.description.clone(),
        catalog_item_id: spec.catalog_item_id,
        account_id: spec.account_id,
        quantity,
        unit_price,
        discount_percent: discount,
        extended: calc.extended,
        line_discount: calc.line_discount,
        doc_discount_share: calc.doc_discount_share,
        tax_base: calc.tax_base,
        net_amount: calc.net,
        tax_amount: calc.tax,
        gross_amount: calc.gross,
        tax_code: settlement.settled.code.clone(),
        tax_mode: calc.tax_mode_applied,
        uom_code: spec.uom_code.clone(),
        source_line_ref: None,
        dimension_set_id: spec.dimension_set_id,
        detail: input_credit::line_detail(&spec.tax),
        tax_source: Some(settlement.settled.source),
        determined_tax_code: settlement.settled.determined_code.clone(),
        tax_reason: settlement.settled.reason.clone(),
        tax_determination: Some(settlement.record.clone()),
        row_version: 1,
    };
    let of = Purchase {
        kind,
        party_id: Some(party_id),
        original_header_id: None,
    };
    let lines = std::slice::from_ref(&line);
    let credits =
        input_credit::preview_on(tx, &entity_id, &of, lines, &date.to_db_string()).await?;
    input_credit::refuse_unusable_overrides(lines, &credits)?;
    let credit = credits.into_iter().next().flatten();
    let input_tax = match calc.charge_basis {
        ChargeBasis::ReverseCharge => calc.self_assessed,
        _ => calc.tax,
    };
    Ok(UnsavedLine {
        split: Split::of(input_tax, credit.as_ref()),
        calc,
        credit,
    })
}
