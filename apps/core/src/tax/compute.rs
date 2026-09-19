//! Exact-decimal tax computation (exclusive and inclusive, flat or compound).
//!
//! Components apply in array order. A component without `compound` taxes the
//! net base; a compound component taxes the running subtotal (base + prior
//! component taxes) — the classic "tax-on-tax" model. All component amounts
//! are quantized `round4` (half-even, Monetary_Strings). In inclusive mode
//! the base is derived by dividing the gross by the effective divisor
//! `D = 1 + Σ flat rates + compound products`; any rounding residual is
//! folded into the LAST component so `base + Σ components == gross` holds
//! exactly (Req 3.5).
//!
//! Validates: Requirements 3.2, 3.3, 3.4, 3.5.

use crate::tax::types::{TaxCode, TaxComponentAmount, TaxComputation, TaxMode};
use rust_decimal::{Decimal, RoundingStrategy};

/// 4dp half-even quantization — the Monetary_Strings rounding rule.
fn round4(v: Decimal) -> Decimal {
    v.round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven)
}

/// Error when computing tax against a code's definition.
#[derive(Debug)]
pub enum TaxComputeError {
    /// An amount field failed to parse as a decimal.
    Amount(String),
    /// A component rate failed to parse or is negative.
    Rate { component: String, rate: String },
    /// The code has no components.
    EmptyComponents,
    /// Given amount is negative.
    NegativeAmount,
}

impl TaxComputeError {
    pub fn message(&self) -> String {
        match self {
            TaxComputeError::Amount(a) => format!("invalid amount '{a}'"),
            TaxComputeError::Rate { component, rate } => {
                format!("invalid rate '{rate}' for component '{component}'")
            }
            TaxComputeError::EmptyComponents => "tax code has no components".to_string(),
            TaxComputeError::NegativeAmount => "amount must not be negative".to_string(),
        }
    }
}

impl std::fmt::Display for TaxComputeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}
impl std::error::Error for TaxComputeError {}

fn parse_rate(raw: &str, component: &str) -> Result<Decimal, TaxComputeError> {
    let pct: Decimal = raw.trim().parse().map_err(|_| TaxComputeError::Rate {
        component: component.to_string(),
        rate: raw.to_string(),
    })?;
    if pct < Decimal::ZERO {
        return Err(TaxComputeError::Rate {
            component: component.to_string(),
            rate: raw.to_string(),
        });
    }
    Ok(pct / Decimal::from(100))
}

/// The effective divisor for inclusive extraction: simulate the sequential
/// application on a unit base — `D` such that `base * D == gross` before
/// rounding.
fn effective_divisor(code: &TaxCode) -> Result<Decimal, TaxComputeError> {
    let mut divisor = Decimal::ONE;
    for c in &code.components {
        let r = parse_rate(&c.rate, &c.name)?;
        if c.compound {
            divisor += divisor * r;
        } else {
            divisor += r;
        }
    }
    Ok(divisor)
}

/// Sequential component application on `base`: returns quantized component
/// amounts in order and their sum.
fn apply_components(
    base: Decimal,
    code: &TaxCode,
) -> Result<Vec<(String, String, String, Decimal)>, TaxComputeError> {
    let mut subtotal = base;
    let mut out = Vec::with_capacity(code.components.len());
    for c in &code.components {
        let r = parse_rate(&c.rate, &c.name)?;
        let taxable = if c.compound { subtotal } else { base };
        let tax = round4(taxable * r);
        subtotal += tax;
        out.push((c.name.clone(), c.rate.clone(), c.account_number.clone(), tax));
    }
    Ok(out)
}

/// Compute a tax for `given` against `code`.
///
/// `mode_override` picks the direction; `None` uses `code.inclusive`.
/// - Exclusive: `given` is the net base → `gross = base + Σ tax`.
/// - Inclusive: `given` is the gross → `base = round4(gross / D)`; component
///   amounts are extracted and the last component absorbs residual so the
///   identity `base + Σ tax == gross` is exact.
pub fn compute_tax(
    given: Decimal,
    code: &TaxCode,
    mode_override: Option<TaxMode>,
) -> Result<TaxComputation, TaxComputeError> {
    if code.components.is_empty() {
        return Err(TaxComputeError::EmptyComponents);
    }
    if given < Decimal::ZERO {
        return Err(TaxComputeError::NegativeAmount);
    }
    // Canonical Monetary_String scale: sub-scale input (e.g. "0.00015")
    // quantizes ONCE up front so the inclusive residual and the returned
    // gross share the same 4dp value — `base + Σ components == gross` then
    // survives independent `format_money` rendering.
    let given = round4(given);
    let mode = mode_override.unwrap_or(if code.inclusive {
        TaxMode::Inclusive
    } else {
        TaxMode::Exclusive
    });

    let base = match mode {
        TaxMode::Exclusive => round4(given),
        TaxMode::Inclusive => {
            let d = effective_divisor(code)?;
            if d.is_zero() {
                return Err(TaxComputeError::EmptyComponents);
            }
            round4(given / d)
        }
    };

    let mut rows = apply_components(base, code)?;

    if mode == TaxMode::Inclusive {
        // Residual absorption: the last component makes
        // base + Σ components == gross exactly.
        let sum: Decimal = rows.iter().map(|r| r.3).sum();
        let residual = given - (base + sum);
        if let Some(last) = rows.last_mut() {
            last.3 = round4(last.3 + residual);
        }
    }

    let tax_total: Decimal = rows.iter().map(|r| r.3).sum();
    let gross = match mode {
        TaxMode::Exclusive => base + tax_total,
        TaxMode::Inclusive => given,
    };

    Ok(TaxComputation {
        code: code.code.clone(),
        mode: match mode {
            TaxMode::Exclusive => "EXCLUSIVE",
            TaxMode::Inclusive => "INCLUSIVE",
        }
        .to_string(),
        base_amount: crate::render::format_money(&base),
        tax_amount: crate::render::format_money(&tax_total),
        gross_amount: crate::render::format_money(&gross),
        components: rows
            .into_iter()
            .map(|(name, rate, account_number, tax_amount)| TaxComponentAmount {
                name,
                rate,
                account_number,
                tax_amount: crate::render::format_money(&tax_amount),
            })
            .collect(),
    })
}

/// Convenience: `compute_tax` from a decimal STRING amount (API boundary).
pub fn compute_tax_str(
    amount: &str,
    code: &TaxCode,
    mode_override: Option<TaxMode>,
) -> Result<TaxComputation, TaxComputeError> {
    let given: Decimal = amount
        .trim()
        .parse()
        .map_err(|_| TaxComputeError::Amount(amount.to_string()))?;
    compute_tax(given, code, mode_override)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn code(inclusive: bool, components: &[(&str, &str, bool)]) -> TaxCode {
        TaxCode {
            id: None,
            code: "T".into(),
            name: "Test".into(),
            jurisdiction: "IN".into(),
            inclusive,
            components: components
                .iter()
                .map(|(name, rate, compound)| crate::tax::types::TaxComponentSpec {
                    name: name.to_string(),
                    rate: rate.to_string(),
                    account_number: "2100".to_string(),
                    compound: *compound,
                })
                .collect(),
            is_active: true,
        }
    }

    fn dec(s: &str) -> Decimal {
        s.parse().unwrap()
    }

    #[test]
    // Validates: Requirements 3.2
    fn exclusive_flat_single_component() {
        let c = code(false, &[("GST", "18", false)]);
        let out = compute_tax_str("1000", &c, None).unwrap();
        assert_eq!(out.base_amount, "1000.0000");
        assert_eq!(out.tax_amount, "180.0000");
        assert_eq!(out.gross_amount, "1180.0000");
        assert_eq!(out.components.len(), 1);
        assert_eq!(out.components[0].tax_amount, "180.0000");
    }

    #[test]
    // Validates: Requirements 3.2, 3.3
    fn exclusive_split_components_sum_exactly() {
        // CGST 9% + SGST 9% on 999.99
        let c = code(false, &[("CGST", "9", false), ("SGST", "9", false)]);
        let out = compute_tax_str("999.99", &c, None).unwrap();
        let total: Decimal = out
            .components
            .iter()
            .map(|c| dec(&c.tax_amount))
            .sum();
        assert_eq!(dec(&out.base_amount) + total, dec(&out.gross_amount));
    }

    #[test]
    // Validates: Requirements 3.2, 3.3
    fn compound_component_applies_on_running_subtotal() {
        // Base 100, GST 5% flat then QST 9.975% compound on 105
        let c = code(
            false,
            &[("GST", "5", false), ("QST", "9.975", true)],
        );
        let out = compute_tax_str("100", &c, None).unwrap();
        assert_eq!(out.components[0].tax_amount, "5.0000");
        // 105 * 0.09975 = 10.473750 → round4 = 10.4738
        assert_eq!(out.components[1].tax_amount, "10.4738");
        assert_eq!(out.gross_amount, "115.4738");
    }

    #[test]
    // Validates: Requirements 3.2
    fn inclusive_extracts_base_and_holds_identity() {
        let c = code(true, &[("VAT", "20", false)]);
        let out = compute_tax_str("120.00", &c, None).unwrap();
        assert_eq!(out.base_amount, "100.0000");
        assert_eq!(out.tax_amount, "20.0000");
        assert_eq!(out.gross_amount, "120.0000");
    }

    #[test]
    // Validates: Requirements 3.2
    fn inclusive_residual_folds_into_last_component() {
        // 119.9999 gross at 20% — base = 99.999916… → 99.9999, tax 19.9999…
        let c = code(true, &[("VAT", "20", false)]);
        let out = compute_tax_str("119.9999", &c, None).unwrap();
        let sum: Decimal = out
            .components
            .iter()
            .map(|c| dec(&c.tax_amount))
            .sum();
        assert_eq!(dec(&out.base_amount) + sum, dec(&out.gross_amount));
        assert_eq!(out.gross_amount, "119.9999");
    }

    #[test]
    // Validates: Requirements 3.2
    fn negative_and_garbage_amounts_rejected() {
        let c = code(false, &[("GST", "18", false)]);
        assert!(matches!(
            compute_tax_str("-5", &c, None),
            Err(TaxComputeError::NegativeAmount)
        ));
        assert!(matches!(
            compute_tax_str("abc", &c, None),
            Err(TaxComputeError::Amount(_))
        ));
    }

    #[test]
    // Validates: Requirements 3.1
    fn invalid_rate_and_empty_components_rejected() {
        let mut c = code(false, &[("GST", "nope", false)]);
        assert!(matches!(
            compute_tax_str("100", &c, None),
            Err(TaxComputeError::Rate { .. })
        ));
        c.components.clear();
        assert!(matches!(
            compute_tax_str("100", &c, None),
            Err(TaxComputeError::EmptyComponents)
        ));
    }

    // Property: exclusive computation always satisfies
    // `gross == base + Σ component_tax` with every amount a 4dp string —
    // for arbitrary amounts, component counts, rates, and compound mixes.
    // Validates: Requirements 3.2, 3.3
    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(128))]

        #[test]
        fn exclusive_identity_holds_for_arbitrary_codes(
            cents in 0u64..10_000_000u64,
            components in proptest::collection::vec(
                (proptest::string::string_regex("[A-Z]{1,4}").unwrap(),
                 0u64..10_000u64,
                 proptest::bool::ANY),
                1..5,
            ),
        ) {
            let amount = format!("{}.{:04}", cents / 10_000, cents % 10_000);
            let specs: Vec<crate::tax::types::TaxComponentSpec> = components
                .iter()
                .map(|(name, rate4, compound)| crate::tax::types::TaxComponentSpec {
                    name: name.clone(),
                    // rates as percent with 2dp, max 100.00%
                    rate: format!("{}.{:02}", rate4 / 100, rate4 % 100),
                    account_number: "2100".into(),
                    compound: *compound,
                })
                .collect();
            let c = TaxCode {
                id: None,
                code: "T".into(),
                name: "Test".into(),
                jurisdiction: "IN".into(),
                inclusive: false,
                components: specs,
                is_active: true,
            };
            let out = compute_tax_str(&amount, &c, None).unwrap();
            let sum: Decimal = out.components.iter().map(|k| dec(&k.tax_amount)).sum();
            prop_assert_eq!(dec(&out.base_amount) + sum, dec(&out.gross_amount));
            prop_assert_eq!(dec(&out.base_amount), round4(dec(&amount)));
        }

        // Property: inclusive computation always reconstructs the given gross
        // exactly (`base + Σ component_tax == gross`) — the residual fold.
        // Validates: Requirements 3.2, 3.3
        #[test]
        fn inclusive_identity_holds_for_arbitrary_codes(
            cents in 0u64..10_000_000u64,
            components in proptest::collection::vec(
                (proptest::string::string_regex("[A-Z]{1,4}").unwrap(),
                 0u64..10_000u64,
                 proptest::bool::ANY),
                1..5,
            ),
        ) {
            let amount = format!("{}.{:04}", cents / 10_000, cents % 10_000);
            let specs: Vec<crate::tax::types::TaxComponentSpec> = components
                .iter()
                .map(|(name, rate4, compound)| crate::tax::types::TaxComponentSpec {
                    name: name.clone(),
                    rate: format!("{}.{:02}", rate4 / 100, rate4 % 100),
                    account_number: "2100".into(),
                    compound: *compound,
                })
                .collect();
            let c = TaxCode {
                id: None,
                code: "T".into(),
                name: "Test".into(),
                jurisdiction: "IN".into(),
                inclusive: true,
                components: specs,
                is_active: true,
            };
            let out = compute_tax_str(&amount, &c, None).unwrap();
            let sum: Decimal = out.components.iter().map(|k| dec(&k.tax_amount)).sum();
            prop_assert_eq!(dec(&out.base_amount) + sum, dec(&out.gross_amount));
            prop_assert_eq!(dec(&out.gross_amount), round4(dec(&amount)));
        }
    }
}
