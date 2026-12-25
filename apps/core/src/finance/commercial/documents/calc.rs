//! The ONE shared document calculator (handoff §10.3): invoices, bills,
//! quotes, credits, previews, and posting all consume this same
//! deterministic pipeline — there is no separate AR/AP arithmetic.
//!
//! Pipeline (fixed order — reordered inputs cannot change the result):
//!
//! 1. **Line extension** — `extended = round4(quantity × unit_price)`.
//!    The sub-4dp drop is recorded as an explicit `Extension` residual.
//! 2. **Line discount** — `line_discount = round4(extended × pct/100)`;
//!    residual recorded. Line discounts precede document discounts.
//! 3. **Document discount distribution** — a percent (applied to the sum
//!    of post-line-discount bases) or an absolute amount is distributed
//!    across lines pro-rata by post-line-discount base in exact 1e-4
//!    minor units; the remainder is allocated to the largest fractional
//!    remainders (ties broken by `line_key`, ascending). Every remainder
//!    unit is a named `DocDiscountAllocation` residual entry — the
//!    allocation is deterministic and reconstructable.
//! 4. **Tax** — via [`crate::tax::compute::compute_tax`] on the
//!    post-allocation base, under the code's own inclusive/exclusive
//!    mode (or the line's declared override). The adapter consumes the
//!    engine's typed `TaxComputation`; arithmetic is never reimplemented
//!    here.
//! 5. **Totals** — `net_total + tax_total == gross_total` exactly, and
//!    `extended_total − discount_total` equals `net_total` (exclusive
//!    pricing) or `gross_total` (inclusive pricing) line-by-line and in
//!    aggregate.
//!
//! Sign convention (§10.3): all calculated amounts are non-negative
//! magnitudes. A credit/debit note carries positive amounts; the posting
//! adapter mirrors debit/credit sides by document kind — negative line
//! values never enter the engine (which rejects them anyway).
//!
//! Precision contract (contracts/v1/precision-and-rounding.md): money is
//! NUMERIC(28,4) rounded HALF_EVEN at every stored boundary; quantities
//! and unit prices are NUMERIC(28,8); discount percents NUMERIC(9,6).
//! Inputs exceeding those scales/magnitudes are rejected — nothing is
//! silently re-rounded.

use rust_decimal::{Decimal, RoundingStrategy};

pub use crate::tax::types::ChargeBasis;
use crate::tax::types::{TaxCode, TaxMode};

use super::error::DocumentError;

/// NUMERIC(28,4) — |v| < 1e24 (24 integer digits).
const MONEY_DOMAIN_BOUND: u128 = 1_000_000_000_000_000_000_000_000;
const MONEY_SCALE_BOUND: u32 = 4;
const QUANTITY_SCALE_BOUND: u32 = 8;
const PERCENT_SCALE_BOUND: u32 = 6;

/// One 1e-4 minor unit.
const ONE_MINOR: Decimal = Decimal::from_parts(1, 0, 0, false, MONEY_SCALE_BOUND);

/// One line's calculator input. `line_key` is echoed back on output and
/// residual entries — the caller supplies its stable identity (the
/// persisted `ordinal`).
#[derive(Debug, Clone)]
pub struct CalcLineInput {
    pub line_key: String,
    /// NUMERIC(28,8), strictly positive.
    pub quantity: Decimal,
    /// NUMERIC(28,8), non-negative.
    pub unit_price: Decimal,
    /// NUMERIC(9,6), 0..=100.
    pub discount_percent: Decimal,
    /// The resolved tax code — `None` = untaxed line. Arithmetic stays
    /// inside the engine (`tax::compute`); never duplicated here.
    pub tax_code: Option<TaxCode>,
    /// Per-line override of the code's inclusive/exclusive mode. Valid
    /// only with `tax_code`.
    pub tax_mode: Option<TaxMode>,
}

/// Document-level discount — percent of the post-line-discount base or
/// an absolute amount in document currency.
#[derive(Debug, Clone)]
pub enum DocDiscount {
    Percent(Decimal),
    Amount(Decimal),
}

/// The whole calculator input — pure values, no I/O.
#[derive(Debug, Clone)]
pub struct CalcInput {
    pub lines: Vec<CalcLineInput>,
    pub doc_discount: Option<DocDiscount>,
}

/// One computed tax component (engine output, typed).
#[derive(Debug, Clone, PartialEq)]
pub struct TaxComponentCalc {
    pub name: String,
    /// The component's declared rate text (percent, e.g. `"20"`).
    pub rate: String,
    /// The component's chart account — carried into the journal plan. On a
    /// reverse-charge line this is the reverse-charge payable (credited).
    pub account_number: String,
    /// Reverse charge only: the account the self-assessed tax is debited to
    /// (the input-credit account). `None` on every supplier-charged component.
    pub offset_account_number: Option<String>,
    pub tax_amount: Decimal,
}

/// One computed line.
#[derive(Debug, Clone, PartialEq)]
pub struct CalculatedLine {
    pub line_key: String,
    /// `round4(quantity × unit_price)`.
    pub extended: Decimal,
    /// `round4(extended × discount_percent/100)`.
    pub line_discount: Decimal,
    /// This line's allocated share of the document discount.
    pub doc_discount_share: Decimal,
    /// `extended − line_discount − doc_discount_share` — the tax base.
    pub tax_base: Decimal,
    /// Post-tax net (exclusive: `tax_base`; inclusive: engine base).
    pub net: Decimal,
    /// Tax the supplier charges and is paid. Zero on a reverse-charge line.
    pub tax: Decimal,
    /// What the supplier is owed for the line: `net + tax`.
    pub gross: Decimal,
    /// Who charges the line's tax. `ReverseCharge` means the components are
    /// self-assessed: they sum to `self_assessed`, never to `tax`.
    pub charge_basis: ChargeBasis,
    /// Tax the recipient assesses on itself (reverse charge). It is owed to
    /// the tax authority, never to the supplier, so it is in neither `tax`
    /// nor `gross`. Zero on every supplier-charged line.
    pub self_assessed: Decimal,
    pub tax_code: Option<String>,
    /// The mode the tax actually computed under.
    pub tax_mode_applied: Option<TaxMode>,
    pub components: Vec<TaxComponentCalc>,
}

/// Which rounding step produced a residual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResidualKind {
    /// Sub-4dp drop when `quantity × unit_price` was rounded.
    Extension,
    /// Sub-4dp drop when a line discount was rounded.
    LineDiscount,
    /// Minor-unit remainder assigned to this line during document-
    /// discount distribution.
    DocDiscountAllocation,
}

/// An explicit, attributable rounding residual — never hidden
/// (§10.3: "explicitly and deterministically allocated, not silently
/// absorbed or posted to a suspense account").
#[derive(Debug, Clone, PartialEq)]
pub struct ResidualEntry {
    pub kind: ResidualKind,
    pub line_key: Option<String>,
    /// The signed residual — `raw − rounded` for rounding steps (≤
    /// 5e-5 in magnitude), positive minor units for allocations.
    pub amount: Decimal,
}

/// The computed document.
#[derive(Debug, Clone, PartialEq)]
pub struct CalculatedDocument {
    pub lines: Vec<CalculatedLine>,
    pub extended_total: Decimal,
    pub discount_total: Decimal,
    pub net_total: Decimal,
    pub tax_total: Decimal,
    pub gross_total: Decimal,
    /// Sum of the lines' `self_assessed` — outside `tax_total` and
    /// `gross_total`, so `net_total + tax_total == gross_total` still holds.
    pub self_assessed_total: Decimal,
    /// Signed sum of all residual entries — surfaced on the issued
    /// header, never absorbed into any total.
    pub residual_net: Decimal,
    pub residuals: Vec<ResidualEntry>,
}

impl CalculatedDocument {
    /// Whether the document charges tax both ways: at least one
    /// reverse-charge line beside a line whose supplier charges tax. A
    /// supplier bills one way or the other, so such a document is not issued.
    /// Untaxed and zero-tax lines may sit beside reverse-charge lines.
    pub fn mixes_charge_bases(&self) -> bool {
        let reverse = self
            .lines
            .iter()
            .any(|l| l.charge_basis == ChargeBasis::ReverseCharge);
        let supplier_taxed = self
            .lines
            .iter()
            .any(|l| l.charge_basis == ChargeBasis::Supplier && !l.tax.is_zero());
        reverse && supplier_taxed
    }
}

/// `round_dp_with_strategy(4, MidpointNearestEven)` — the contract's
/// `Money` rounding at the stored boundary.
fn round4(v: Decimal) -> Decimal {
    v.round_dp_with_strategy(MONEY_SCALE_BOUND, RoundingStrategy::MidpointNearestEven)
}

fn check_scale(v: Decimal, max_scale: u32, what: &str) -> Result<(), DocumentError> {
    if v.scale() > max_scale {
        return Err(DocumentError::forbidden(format!(
            "{what}:scale_exceeds:{max_scale}"
        )));
    }
    Ok(())
}

fn checked_mul(a: Decimal, b: Decimal, what: &str) -> Result<Decimal, DocumentError> {
    a.checked_mul(b)
        .ok_or_else(|| DocumentError::forbidden(format!("{what}:overflow")))
}

fn checked_add(a: Decimal, b: Decimal) -> Result<Decimal, DocumentError> {
    a.checked_add(b)
        .ok_or_else(|| DocumentError::forbidden("total:overflow"))
}

fn checked_sub(a: Decimal, b: Decimal) -> Result<Decimal, DocumentError> {
    a.checked_sub(b)
        .ok_or_else(|| DocumentError::forbidden("total:overflow"))
}

/// Exact 1e-4 minor units of a round4 money value (caller guarantees
/// scale ≤ 4 via `round4`).
fn minor_units(v: Decimal) -> i128 {
    let mut x = v;
    x.rescale(MONEY_SCALE_BOUND);
    x.mantissa()
}

/// Calculate a document. Pure and deterministic — same input, same
/// output, no clock or environment reads. The order of `lines` is
/// preserved on output.
pub fn calculate(input: &CalcInput) -> Result<CalculatedDocument, DocumentError> {
    if input.lines.is_empty() {
        return Err(DocumentError::forbidden("lines:empty"));
    }
    if input.lines.len() > 10_000 {
        return Err(DocumentError::forbidden("lines:bound"));
    }

    // -- pass 1: extension + line discount --------------------------------
    let mut extendeds = Vec::with_capacity(input.lines.len());
    let mut line_discounts = Vec::with_capacity(input.lines.len());
    let mut bases = Vec::with_capacity(input.lines.len());
    let mut residuals: Vec<ResidualEntry> = Vec::new();

    for line in &input.lines {
        check_scale(line.quantity, QUANTITY_SCALE_BOUND, "quantity")?;
        check_scale(line.unit_price, QUANTITY_SCALE_BOUND, "unit_price")?;
        check_scale(
            line.discount_percent,
            PERCENT_SCALE_BOUND,
            "discount_percent",
        )?;
        if line.quantity <= Decimal::ZERO {
            return Err(DocumentError::forbidden("quantity:non_positive"));
        }
        if line.unit_price < Decimal::ZERO {
            return Err(DocumentError::forbidden("unit_price:negative"));
        }
        if line.discount_percent < Decimal::ZERO || line.discount_percent > Decimal::from(100u32) {
            return Err(DocumentError::forbidden("discount_percent:range"));
        }
        if line.tax_mode.is_some() && line.tax_code.is_none() {
            return Err(DocumentError::forbidden("tax_mode_without_code"));
        }
        if let Some(code) = &line.tax_code {
            if code.components.is_empty() {
                return Err(DocumentError::forbidden("tax_code_empty_components"));
            }
            if !code.is_active {
                return Err(DocumentError::forbidden("tax_code_inactive"));
            }
        }

        let ext_raw = checked_mul(line.quantity, line.unit_price, "line_extension")?;
        let ext = round4(ext_raw);
        let r = ext_raw - ext;
        if !r.is_zero() {
            residuals.push(ResidualEntry {
                kind: ResidualKind::Extension,
                line_key: Some(line.line_key.clone()),
                amount: r,
            });
        }
        // Domain bound: stored money must fit NUMERIC(28,4).
        let abs = ext.abs();
        if abs >= Decimal::from(1_000_000_000_000_000_000_000_000u128) {
            return Err(DocumentError::forbidden("line_extension:domain"));
        }

        let ld_raw = checked_mul(
            ext,
            line.discount_percent / Decimal::from(100u32),
            "line_discount",
        )?;
        let ld = round4(ld_raw);
        let r = ld_raw - ld;
        if !r.is_zero() {
            residuals.push(ResidualEntry {
                kind: ResidualKind::LineDiscount,
                line_key: Some(line.line_key.clone()),
                amount: r,
            });
        }

        let base = checked_sub(ext, ld)?;
        extendeds.push(ext);
        line_discounts.push(ld);
        bases.push(base);
    }

    // -- pass 2: document discount distribution (largest remainder) ------
    let total_base = bases
        .iter()
        .try_fold(Decimal::ZERO, |a, b| checked_add(a, *b))?;
    if total_base >= Decimal::from(MONEY_DOMAIN_BOUND) {
        return Err(DocumentError::forbidden("document_base:domain"));
    }
    let doc_total = match &input.doc_discount {
        None => Decimal::ZERO,
        Some(DocDiscount::Percent(p)) => {
            check_scale(*p, PERCENT_SCALE_BOUND, "doc_discount_percent")?;
            if *p < Decimal::ZERO || *p > Decimal::from(100u32) {
                return Err(DocumentError::forbidden("doc_discount_percent:range"));
            }
            round4(checked_mul(
                total_base,
                *p / Decimal::from(100u32),
                "doc_discount",
            )?)
        }
        Some(DocDiscount::Amount(a)) => {
            check_scale(*a, MONEY_SCALE_BOUND, "doc_discount_amount")?;
            if *a < Decimal::ZERO {
                return Err(DocumentError::forbidden("doc_discount_amount:negative"));
            }
            *a
        }
    };
    if doc_total > total_base {
        return Err(DocumentError::forbidden("doc_discount_exceeds_net"));
    }

    let mut shares = vec![Decimal::ZERO; input.lines.len()];
    if !doc_total.is_zero() && !total_base.is_zero() {
        // Largest-remainder pro-rata, exact to 1e-4 minor units. Floor
        // shares are computed in Decimal space (`base/total ∈ [0,1]`, so
        // the product `share ≤ doc_total` never overflows); leftover
        // units go to the largest fractional remainders, ties by
        // ascending `line_key`. Determinism is contractual here — the
        // exact same input must allocate identically every time.
        let doc_u = minor_units(doc_total);
        let mut order: Vec<(Decimal, usize)> = Vec::with_capacity(bases.len());
        let mut allocated = Decimal::ZERO;
        for (i, b) in bases.iter().enumerate() {
            // `b / total_base ∈ [0,1]` first — multiplying before
            // dividing would overflow Decimal at domain extremes.
            let exact = checked_mul(*b / total_base, doc_total, "doc_discount")?;
            let share = exact.round_dp_with_strategy(MONEY_SCALE_BOUND, RoundingStrategy::ToZero);
            allocated = checked_add(allocated, share)?;
            shares[i] = share;
            order.push((exact - share, i));
        }
        // Leftover sits within ±line_count minor units by construction
        // (each share errs by at most one unit at the 1e-4 boundary).
        // Hand remainder units to the largest remainders; reclaim from
        // the smallest when the floor overshoots — Σ shares always lands
        // on `doc_total` exactly.
        let mut leftover = doc_u - minor_units(allocated);
        order.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(input.lines[a.1].line_key.cmp(&input.lines[b.1].line_key))
        });
        let mut cursor = 0usize;
        while leftover > 0 {
            let i = order[cursor % order.len()].1;
            shares[i] += ONE_MINOR;
            leftover -= 1;
            residuals.push(ResidualEntry {
                kind: ResidualKind::DocDiscountAllocation,
                line_key: Some(input.lines[i].line_key.clone()),
                amount: ONE_MINOR,
            });
            cursor += 1;
        }
        let mut cursor = 0usize;
        while leftover < 0 {
            let i = order[order.len() - 1 - (cursor % order.len())].1;
            if shares[i] > Decimal::ZERO {
                shares[i] -= ONE_MINOR;
                leftover += 1;
            }
            cursor += 1;
        }
    }

    // -- pass 3: tax through the engine ----------------------------------
    let mut out_lines = Vec::with_capacity(input.lines.len());
    for (i, line) in input.lines.iter().enumerate() {
        let base = checked_sub(checked_sub(extendeds[i], line_discounts[i])?, shares[i])?;
        let basis = line
            .tax_code
            .as_ref()
            .map_or(ChargeBasis::Supplier, TaxCode::charge_basis);
        let (net, tax, gross, components, applied) = match &line.tax_code {
            None => (base, Decimal::ZERO, base, Vec::new(), None),
            Some(code) => {
                let mode = line.tax_mode.unwrap_or(if code.inclusive {
                    TaxMode::Inclusive
                } else {
                    TaxMode::Exclusive
                });
                // Reverse-charge tax is assessed on top of what the supplier
                // bills: there is no price that "includes" it.
                if basis == ChargeBasis::ReverseCharge && mode == TaxMode::Inclusive {
                    return Err(DocumentError::forbidden("reverse_charge_inclusive"));
                }
                let comp = crate::tax::compute::compute_tax(base, code, Some(mode))
                    .map_err(|e| DocumentError::forbidden(format!("tax_compute:{e:?}")))?;
                let base_amount: Decimal = comp
                    .base_amount
                    .parse()
                    .map_err(|_| DocumentError::dependency("tax_base_decode"))?;
                let tax_amount: Decimal = comp
                    .tax_amount
                    .parse()
                    .map_err(|_| DocumentError::dependency("tax_amount_decode"))?;
                let gross_amount: Decimal = comp
                    .gross_amount
                    .parse()
                    .map_err(|_| DocumentError::dependency("tax_gross_decode"))?;
                let mut comps = Vec::with_capacity(comp.components.len());
                // The engine returns components in the code's own order.
                for (c, declared) in comp.components.iter().zip(&code.components) {
                    comps.push(TaxComponentCalc {
                        name: c.name.clone(),
                        rate: c.rate.clone(),
                        account_number: c.account_number.clone(),
                        offset_account_number: declared.offset_account_number.clone(),
                        tax_amount: c
                            .tax_amount
                            .parse()
                            .map_err(|_| DocumentError::dependency("tax_comp_tax_decode"))?,
                    });
                }
                (base_amount, tax_amount, gross_amount, comps, Some(mode))
            }
        };
        // Reverse charge: the engine's tax is self-assessed, the supplier is
        // owed the net only. The components keep their amounts.
        let (tax, gross, self_assessed) = match basis {
            ChargeBasis::Supplier => (tax, gross, Decimal::ZERO),
            ChargeBasis::ReverseCharge => (Decimal::ZERO, net, tax),
        };
        out_lines.push(CalculatedLine {
            line_key: line.line_key.clone(),
            extended: extendeds[i],
            line_discount: line_discounts[i],
            doc_discount_share: shares[i],
            tax_base: base,
            net,
            tax,
            gross,
            charge_basis: basis,
            self_assessed,
            tax_code: line.tax_code.as_ref().map(|c| c.code.clone()),
            tax_mode_applied: applied,
            components,
        });
    }

    let mut extended_total = Decimal::ZERO;
    let mut discount_total = Decimal::ZERO;
    let mut net_total = Decimal::ZERO;
    let mut tax_total = Decimal::ZERO;
    let mut gross_total = Decimal::ZERO;
    let mut self_assessed_total = Decimal::ZERO;
    for l in &out_lines {
        extended_total = checked_add(extended_total, l.extended)?;
        discount_total = checked_add(
            discount_total,
            checked_add(l.line_discount, l.doc_discount_share)?,
        )?;
        net_total = checked_add(net_total, l.net)?;
        tax_total = checked_add(tax_total, l.tax)?;
        gross_total = checked_add(gross_total, l.gross)?;
        self_assessed_total = checked_add(self_assessed_total, l.self_assessed)?;
    }
    // The construction guarantees net+tax=gross per line; assert the
    // aggregate holds (a broken invariant is a defect, not a result).
    if checked_add(net_total, tax_total)? != gross_total {
        return Err(DocumentError::unbalanced_posting("calc:net_tax_gross"));
    }

    let residual_net = residuals
        .iter()
        .try_fold(Decimal::ZERO, |a, r| checked_add(a, r.amount))?;

    Ok(CalculatedDocument {
        lines: out_lines,
        extended_total,
        discount_total,
        net_total,
        tax_total,
        gross_total,
        self_assessed_total,
        residual_net,
        residuals,
    })
}
