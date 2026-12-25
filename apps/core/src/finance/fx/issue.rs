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
    CalculatedDocument, CalculatedLine, ChargeBasis, TaxComponentCalc,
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
/// `net`/`components[].tax_amount` exact at 4dp — except a taxed line's tax
/// and gross, which follow the converted components so the plan balances on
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
            offset_account_number: comp.offset_account_number.clone(),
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
    // The components are what the journal posts, so a taxed line's
    // functional tax is the sum of its converted components. Converting the
    // line's tax on its own can differ from that sum by a rounding unit
    // (each leg rounds independently), and the control leg, built from the
    // line taxes, would then miss the tax lines by that unit.
    //
    // A reverse-charge line's components are self-assessed: their sum is the
    // line's functional `self_assessed` and stays out of what the supplier is
    // owed, exactly as in the transaction currency.
    let summed: Decimal = components.iter().map(|c| c.tax_amount).sum();
    let (line_tax, line_gross, line_self_assessed) = match line.charge_basis {
        ChargeBasis::ReverseCharge => (Decimal::ZERO, net.functional_amount, summed),
        ChargeBasis::Supplier if components.is_empty() => (
            tax.functional_amount,
            gross.functional_amount,
            Decimal::ZERO,
        ),
        ChargeBasis::Supplier => (summed, net.functional_amount + summed, Decimal::ZERO),
    };
    let detail = serde_json::json!({
        "line_key": line.line_key,
        "net": crate::render::format_money(&net.functional_amount),
        "tax": crate::render::format_money(&line_tax),
        "gross": crate::render::format_money(&line_gross),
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
            tax: line_tax,
            gross: line_gross,
            charge_basis: line.charge_basis,
            self_assessed: line_self_assessed,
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
    let mut self_assessed_total = Decimal::ZERO;
    let mut extended_total = Decimal::ZERO;
    let mut discount_total = Decimal::ZERO;
    let mut leg_residuals = Decimal::ZERO;
    for line in &calc.lines {
        let (cl, detail, leg_resid) = convert_line(line, &source_currency, bound)?;
        net_total += cl.net;
        tax_total += cl.tax;
        self_assessed_total += cl.self_assessed;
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
            self_assessed_total,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::commercial::documents::calc::CalculatedLine;
    use crate::finance::context::values::{ConversionDirection, FxRate};

    fn component(name: &str, amount: Decimal) -> TaxComponentCalc {
        TaxComponentCalc {
            name: name.into(),
            rate: "9".into(),
            account_number: "2300".into(),
            offset_account_number: None,
            tax_amount: amount,
        }
    }

    /// Two components of 0.0001 each convert to 0.0000 each at a rate of
    /// 0.5 (half-even), while their line tax of 0.0002 converts to 0.0001:
    /// the line's functional tax must be the components' sum, or the
    /// control leg built from it misses the tax lines by one unit.
    #[test]
    fn a_taxed_lines_functional_tax_is_the_sum_of_its_converted_components() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let inr = CurrencyCode::parse("INR").unwrap();
        let bound = BoundRate {
            rate_version_id: Uuid::nil(),
            rate_id: Uuid::nil(),
            rate: FxRate::new(Decimal::new(5, 1), usd, inr).unwrap(),
            direction: ConversionDirection::BaseToQuote,
            value_date: crate::finance::context::AccountingDate::parse("2026-06-01").unwrap(),
        };
        let one = Decimal::ONE;
        let line = CalculatedLine {
            line_key: "1".into(),
            extended: one,
            line_discount: Decimal::ZERO,
            doc_discount_share: Decimal::ZERO,
            tax_base: one,
            net: one,
            tax: Decimal::new(2, 4),
            gross: one + Decimal::new(2, 4),
            charge_basis: ChargeBasis::Supplier,
            self_assessed: Decimal::ZERO,
            tax_code: Some("X".into()),
            tax_mode_applied: None,
            components: vec![
                component("CGST", Decimal::new(1, 4)),
                component("SGST", Decimal::new(1, 4)),
            ],
        };
        let (converted, _, _) = convert_line(&line, &usd, &bound).unwrap();
        let summed: Decimal = converted.components.iter().map(|c| c.tax_amount).sum();
        assert_eq!(converted.tax, summed);
        assert_eq!(converted.gross, converted.net + summed);
    }

    #[test]
    fn an_untaxed_line_converts_each_field_on_its_own() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let inr = CurrencyCode::parse("INR").unwrap();
        let bound = BoundRate {
            rate_version_id: Uuid::nil(),
            rate_id: Uuid::nil(),
            rate: FxRate::new(Decimal::new(25, 1), usd, inr).unwrap(),
            direction: ConversionDirection::BaseToQuote,
            value_date: crate::finance::context::AccountingDate::parse("2026-06-01").unwrap(),
        };
        let line = CalculatedLine {
            line_key: "1".into(),
            extended: Decimal::new(100, 0),
            line_discount: Decimal::ZERO,
            doc_discount_share: Decimal::ZERO,
            tax_base: Decimal::new(100, 0),
            net: Decimal::new(100, 0),
            tax: Decimal::ZERO,
            gross: Decimal::new(100, 0),
            charge_basis: ChargeBasis::Supplier,
            self_assessed: Decimal::ZERO,
            tax_code: None,
            tax_mode_applied: None,
            components: Vec::new(),
        };
        let (converted, _, _) = convert_line(&line, &usd, &bound).unwrap();
        assert_eq!(converted.net, Decimal::new(250, 0));
        assert_eq!(converted.tax, Decimal::ZERO);
        assert_eq!(converted.gross, Decimal::new(250, 0));
    }

    /// A reverse-charge bill in a foreign currency still owes the supplier
    /// the net only: the converted components are self-assessed, not tax.
    #[test]
    fn a_reverse_charge_line_keeps_its_tax_out_of_the_functional_gross() {
        let usd = CurrencyCode::parse("USD").unwrap();
        let inr = CurrencyCode::parse("INR").unwrap();
        let bound = BoundRate {
            rate_version_id: Uuid::nil(),
            rate_id: Uuid::nil(),
            rate: FxRate::new(Decimal::new(80, 0), usd, inr).unwrap(),
            direction: ConversionDirection::BaseToQuote,
            value_date: crate::finance::context::AccountingDate::parse("2026-06-01").unwrap(),
        };
        let mut cgst = component("CGST", Decimal::new(9, 0));
        cgst.offset_account_number = Some("1410".into());
        let mut sgst = component("SGST", Decimal::new(9, 0));
        sgst.offset_account_number = Some("1420".into());
        let line = CalculatedLine {
            line_key: "1".into(),
            extended: Decimal::new(100, 0),
            line_discount: Decimal::ZERO,
            doc_discount_share: Decimal::ZERO,
            tax_base: Decimal::new(100, 0),
            net: Decimal::new(100, 0),
            tax: Decimal::ZERO,
            gross: Decimal::new(100, 0),
            charge_basis: ChargeBasis::ReverseCharge,
            self_assessed: Decimal::new(18, 0),
            tax_code: Some("RCM18".into()),
            tax_mode_applied: None,
            components: vec![cgst, sgst],
        };
        let (converted, _, _) = convert_line(&line, &usd, &bound).unwrap();
        assert_eq!(converted.net, Decimal::new(8000, 0));
        assert_eq!(converted.tax, Decimal::ZERO);
        assert_eq!(converted.gross, Decimal::new(8000, 0));
        assert_eq!(converted.self_assessed, Decimal::new(1440, 0));
        assert_eq!(
            converted.components[0].offset_account_number.as_deref(),
            Some("1410")
        );
    }
}
