//! Document-side conversion — the wiring surface `commercial.documents`
//! calls when an issuing document's currency differs from functional.
//!
//! `convert_document` maps a `CalculatedDocument` leg-by-leg through the
//! bound rate (every leg rounds independently under HALF_EVEN; the
//! functional document total is the SUM of the converted legs, so the
//! resulting journal balances by construction — `gross_total_f` is never
//! re-rounded from `gross_total × rate`). The ISSUE conversion row
//! (written by `carry::bind_issue`) binds the document's functional
//! carrying to the rate version used — that version is what replays and
//! settlements honor, never a refetch.

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::commercial::documents::calc::{
    CalculatedDocument, CalculatedLine, TaxComponentCalc,
};
use crate::finance::context::values::{CurrencyCode, CurrencyConversion, RoundingMode};

use super::carry;
use super::error::FxError;
use super::types::BoundRate;

/// One issued document converted to functional at a bound rate.
#[derive(Debug, Clone)]
pub struct DocumentConversion {
    /// Transaction currency (the document's own).
    pub source_currency: CurrencyCode,
    /// Transaction-currency gross total.
    pub source_gross: Decimal,
    /// Functional gross total — the sum of the independently rounded
    /// legs (the posted control figure and the item's functional carry).
    pub functional_gross: Decimal,
    /// The functional-currency calc `build_issue_plan` consumes.
    pub calc: CalculatedDocument,
    /// The doc-level conversion record (functional_amount = leg sum;
    /// rounding_residual = Σ per-leg residuals).
    pub gross_conversion: CurrencyConversion,
    /// Per-line leg detail for the conversion row's `detail` JSONB.
    pub line_legs: serde_json::Value,
    /// The issue journal this conversion binds.
    pub journal_id: Uuid,
}

/// Convert one line's money fields at the bound rate. Every field is an
/// independent HALF_EVEN leg — the converted line keeps
/// `net`/`components[].tax_amount` exact at 4dp and the plan balances on
/// their sum.
fn convert_line(
    line: &CalculatedLine,
    source: &CurrencyCode,
    bound: &BoundRate,
) -> Result<(CalculatedLine, serde_json::Value, Decimal), FxError> {
    let extended = carry::convert_at(line.extended, source, bound)?;
    let line_discount = carry::convert_at(line.line_discount, source, bound)?;
    let doc_share = carry::convert_at(line.doc_discount_share, source, bound)?;
    let tax_base = carry::convert_at(line.tax_base, source, bound)?;
    let net = carry::convert_at(line.net, source, bound)?;
    let tax = carry::convert_at(line.tax, source, bound)?;
    let gross = carry::convert_at(line.gross, source, bound)?;
    let mut components = Vec::with_capacity(line.components.len());
    let mut component_residuals = Decimal::ZERO;
    for comp in &line.components {
        let c = carry::convert_at(comp.tax_amount, source, bound)?;
        component_residuals += c.rounding_residual;
        components.push(TaxComponentCalc {
            name: comp.name.clone(),
            rate: comp.rate.clone(),
            account_number: comp.account_number.clone(),
            tax_amount: c.functional_amount,
        });
    }
    let leg_residual = extended.rounding_residual
        + line_discount.rounding_residual
        + doc_share.rounding_residual
        + tax_base.rounding_residual
        + net.rounding_residual
        + tax.rounding_residual
        + gross.rounding_residual
        + component_residuals;
    let detail = serde_json::json!({
        "line_key": line.line_key,
        "net": crate::render::format_money(&net.functional_amount),
        "tax": crate::render::format_money(&tax.functional_amount),
        "gross": crate::render::format_money(&gross.functional_amount),
        "leg_residual": leg_residual.to_string(),
    });
    Ok((
        CalculatedLine {
            line_key: line.line_key.clone(),
            extended: extended.functional_amount,
            line_discount: line_discount.functional_amount,
            doc_discount_share: doc_share.functional_amount,
            tax_base: tax_base.functional_amount,
            net: net.functional_amount,
            tax: tax.functional_amount,
            gross: gross.functional_amount,
            tax_code: line.tax_code.clone(),
            tax_mode_applied: line.tax_mode_applied,
            components,
        },
        detail,
        leg_residual,
    ))
}

/// Convert a calculated document into functional at `bound` — pure (the
/// caller posts the journal via `build_issue_plan` + `commit_journal`,
/// then binds carry via `carry::bind_issue`).
pub fn convert_document(
    calc: &CalculatedDocument,
    source_currency: CurrencyCode,
    bound: &BoundRate,
    journal_id: Uuid,
) -> Result<DocumentConversion, FxError> {
    let mut lines = Vec::with_capacity(calc.lines.len());
    let mut legs = Vec::with_capacity(calc.lines.len());
    let mut net_total = Decimal::ZERO;
    let mut tax_total = Decimal::ZERO;
    let mut extended_total = Decimal::ZERO;
    let mut discount_total = Decimal::ZERO;
    let mut leg_residuals = Decimal::ZERO;
    for line in &calc.lines {
        let (cl, detail, leg_resid) = convert_line(line, &source_currency, bound)?;
        net_total += cl.net;
        tax_total += cl.tax;
        extended_total += cl.extended;
        discount_total += cl.line_discount + cl.doc_discount_share;
        leg_residuals += leg_resid;
        legs.push(detail);
        lines.push(cl);
    }
    // The control leg must equal net+tax by construction — the posted
    // functional gross is the sum of converted legs, never a re-round of
    // `source_gross × rate`.
    let gross_total = net_total + tax_total;
    Ok(DocumentConversion {
        source_currency,
        source_gross: calc.gross_total,
        functional_gross: gross_total,
        calc: CalculatedDocument {
            lines,
            extended_total,
            discount_total,
            net_total,
            tax_total,
            gross_total,
            residual_net: leg_residuals,
            residuals: Vec::new(),
        },
        gross_conversion: CurrencyConversion {
            source_amount: calc.gross_total,
            source_currency,
            functional_amount: gross_total,
            functional_currency: bound.functional_currency(),
            direction: bound.direction,
            rate: bound.rate,
            rounding_mode: RoundingMode::HalfEven,
            rounding_residual: leg_residuals,
        },
        line_legs: serde_json::Value::Array(legs),
        journal_id,
    })
}
