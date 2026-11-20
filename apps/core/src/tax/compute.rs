//! Exact-decimal tax computation (exclusive and inclusive, flat or compound).
//!
//! Components apply in array order. A component without `compound` taxes the
//! net base; a compound component taxes the running subtotal (base + prior
//! component taxes) — the classic "tax-on-tax" model. All component amounts
//! are quantized `round4` (half-even, Monetary_Strings). In inclusive mode
//! the base is derived by dividing the gross by the effective divisor
//! `D = 1 + Σ flat rates + compound products`; any rounding residual is
//! reconciled backwards through the components (never below zero) and
//! finally into the base, so `base + Σ components == gross` holds exactly
//! (Req 3.5).
//!
//! Validates: Requirements 3.2, 3.3, 3.4, 3.5.

use crate::tax::types::{TaxCode, TaxComponentAmount, TaxComputation, TaxMode};
use rust_decimal::{Decimal, RoundingStrategy};

/// 4dp half-even quantization — the Monetary_Strings rounding rule.
fn round4(v: Decimal) -> Decimal {
    v.round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven)
}

/// `NUMERIC(28,4)` domain bound: 28 significant digits with 4 fractional.
pub(crate) fn in_domain(v: Decimal) -> bool {
    v.abs() < Decimal::from(1_000_000_000_000_000_000_000_000u128)
}

/// Panic-free decimal ops — used for intermediates (the inclusive divisor
/// is a dimensionless ratio that may legitimately exceed NUMERIC's range).
fn checked_mul(a: Decimal, b: Decimal) -> Result<Decimal, TaxComputeError> {
    a.checked_mul(b)
        .ok_or(TaxComputeError::Overflow("multiplication".to_string()))
}

fn checked_add(a: Decimal, b: Decimal) -> Result<Decimal, TaxComputeError> {
    a.checked_add(b)
        .ok_or(TaxComputeError::Overflow("addition".to_string()))
}

/// Monetary ops — checked arithmetic AND the NUMERIC(28,4) domain on the
/// result, since Rust `Decimal` is wider than PostgreSQL could ever store.
fn bounded_mul(a: Decimal, b: Decimal) -> Result<Decimal, TaxComputeError> {
    let value = checked_mul(a, b)?;
    if !in_domain(value) {
        return Err(TaxComputeError::Overflow("multiplication".to_string()));
    }
    Ok(value)
}

fn bounded_add(a: Decimal, b: Decimal) -> Result<Decimal, TaxComputeError> {
    let value = checked_add(a, b)?;
    if !in_domain(value) {
        return Err(TaxComputeError::Overflow("addition".to_string()));
    }
    Ok(value)
}

/// Checked, domain-bounded sum of monetary rows.
fn bounded_sum<I>(mut items: I) -> Result<Decimal, TaxComputeError>
where
    I: Iterator<Item = Decimal>,
{
    items.try_fold(Decimal::ZERO, bounded_add)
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
    /// A value or intermediate result left the NUMERIC(28,4) domain.
    Overflow(String),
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
            TaxComputeError::Overflow(op) => {
                format!("{op} overflows the NUMERIC(28,4) domain")
            }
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
    if pct < Decimal::ZERO || !in_domain(pct) {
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
            divisor = checked_add(divisor, checked_mul(divisor, r)?)?;
        } else {
            divisor = checked_add(divisor, r)?;
        }
        // Divisor is an unbounded ratio — no in_domain check here.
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
        let tax = round4(bounded_mul(taxable, r)?);
        subtotal = bounded_add(subtotal, tax)?;
        out.push((
            c.name.clone(),
            c.rate.clone(),
            c.account_number.clone(),
            tax,
        ));
    }
    Ok(out)
}

/// Compute a tax for `given` against `code`.
///
/// `mode_override` picks the direction; `None` uses `code.inclusive`.
/// - Exclusive: `given` is the net base → `gross = base + Σ tax`.
/// - Inclusive: `given` is the gross → `base = round4(gross / D)`; the
///   residual reconciles backwards through the components (never negative)
///   and finally the base, so `base + Σ tax == gross` is exact.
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
    if !in_domain(given) {
        return Err(TaxComputeError::Overflow(
            "amount exceeds the NUMERIC(28,4) domain".to_string(),
        ));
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

    let mut base = match mode {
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
        // Residual reconciliation: `residual` walks backwards through the
        // components, subtracting as much as each can hold — a component's
        // own rounding can overshoot the gross on sub-scale inputs, and no
        // component may go negative (posting validation rejects negatives).
        let sum = bounded_sum(rows.iter().map(|r| r.3))?;
        let mut residual = given - (base + sum);
        for row in rows.iter_mut().rev() {
            if residual == Decimal::ZERO {
                break;
            }
            let adjusted = round4(row.3 + residual);
            if adjusted < Decimal::ZERO {
                residual = adjusted;
                row.3 = Decimal::ZERO;
            } else {
                row.3 = adjusted;
                residual = Decimal::ZERO;
            }
        }
        if residual != Decimal::ZERO {
            // Rounded components outgrew the gross even at zero tax —
            // reconcile the base itself (base' = gross - Σ' ≥ 0 always:
            // Σ' = gross - old_base when fully absorbed).
            base = round4(bounded_add(base, residual)?);
        }
    }

    let tax_total = bounded_sum(rows.iter().map(|r| r.3))?;
    let gross = match mode {
        TaxMode::Exclusive => bounded_add(base, tax_total)?,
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
            .map(
                |(name, rate, account_number, tax_amount)| TaxComponentAmount {
                    name,
                    rate,
                    account_number,
                    tax_amount: crate::render::format_money(&tax_amount),
                },
            )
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
                .map(
                    |(name, rate, compound)| crate::tax::types::TaxComponentSpec {
                        name: name.to_string(),
                        rate: rate.to_string(),
                        account_number: "2100".to_string(),
                        input_account_number: None,
                        offset_account_number: None,
                        compound: *compound,
                    },
                )
                .collect(),
            is_active: true,
            pack_id: None,
            pack_version: None,
            registration_id: None,
            effective_from: None,
            effective_to: None,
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
        let total: Decimal = out.components.iter().map(|c| dec(&c.tax_amount)).sum();
        assert_eq!(dec(&out.base_amount) + total, dec(&out.gross_amount));
    }

    #[test]
    // Validates: Requirements 3.2, 3.3
    fn compound_component_applies_on_running_subtotal() {
        // Base 100, GST 5% flat then QST 9.975% compound on 105
        let c = code(false, &[("GST", "5", false), ("QST", "9.975", true)]);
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
        let sum: Decimal = out.components.iter().map(|c| dec(&c.tax_amount)).sum();
        assert_eq!(dec(&out.base_amount) + sum, dec(&out.gross_amount));
        assert_eq!(out.gross_amount, "119.9999");
    }

    #[test]
    // Validates: Requirements 3.2, 3.5
    fn inclusive_residual_never_forces_components_negative() {
        // Rounded components can overshoot a small gross (base 0.0002 at
        // 33%+33%+0% taxes to 0.0004 > 0.0003) — the residual must walk
        // backwards through components and never flip one negative, or the
        // expanded journal would fail posting validation.
        let c = code(
            true,
            &[("A", "33", false), ("B", "33", false), ("C", "0", false)],
        );
        let out = compute_tax_str("0.0003", &c, None).unwrap();
        let sum: Decimal = out.components.iter().map(|c| dec(&c.tax_amount)).sum();
        assert_eq!(dec(&out.base_amount) + sum, dec(&out.gross_amount));
        assert_eq!(out.gross_amount, "0.0003");
        for comp in &out.components {
            assert!(dec(&comp.tax_amount) >= Decimal::ZERO);
        }
        assert!(dec(&out.base_amount) >= Decimal::ZERO);
    }

    #[test]
    // Validates: Requirements 3.1
    fn out_of_domain_values_error_instead_of_panicking() {
        let c = code(false, &[("GST", "18", false)]);
        // Decimal::MAX — parses fine, outside NUMERIC(28,4).
        assert!(matches!(
            compute_tax_str("79228162514264337593543950335", &c, None),
            Err(TaxComputeError::Overflow(_))
        ));
        // Huge rate rejected at parse.
        let c2 = code(false, &[("GST", "79228162514264337593543950335", false)]);
        assert!(matches!(
            compute_tax_str("100", &c2, None),
            Err(TaxComputeError::Rate { .. })
        ));
        // Domain-legal amount × in-domain rate can still overflow the
        // intermediate product — must surface as an error, not panic.
        let c3 = code(false, &[("GST", "99999999999999999999999", false)]);
        assert!(matches!(
            compute_tax_str("999999999999999999999999", &c3, None),
            Err(TaxComputeError::Overflow(_))
        ));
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
                    input_account_number: None,
                    offset_account_number: None,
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
                pack_id: None,
                pack_version: None,
                registration_id: None,
                effective_from: None,
                effective_to: None,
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
                    input_account_number: None,
                    offset_account_number: None,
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
                pack_id: None,
                pack_version: None,
                registration_id: None,
                effective_from: None,
                effective_to: None,
            };
            let out = compute_tax_str(&amount, &c, None).unwrap();
            let sum: Decimal = out.components.iter().map(|k| dec(&k.tax_amount)).sum();
            prop_assert_eq!(dec(&out.base_amount) + sum, dec(&out.gross_amount));
            prop_assert_eq!(dec(&out.gross_amount), round4(dec(&amount)));
            prop_assert!(dec(&out.base_amount) >= Decimal::ZERO);
            for comp in &out.components {
                prop_assert!(dec(&comp.tax_amount) >= Decimal::ZERO);
            }
        }

        // Property: even at sub-cent inclusive grosses, every component stays
        // non-negative while the gross identity holds — rounded components
        // can overshoot when the base rounds down.
        // Validates: Requirements 3.2, 3.5
        #[test]
        fn inclusive_tiny_amounts_stay_non_negative(
            micros in 0u64..10u64,
            components in proptest::collection::vec(
                (proptest::string::string_regex("[A-Z]{1,4}").unwrap(),
                 0u64..10_000u64,
                 proptest::bool::ANY),
                1..5,
            ),
        ) {
            let amount = format!("0.{:04}", micros);
            let specs: Vec<crate::tax::types::TaxComponentSpec> = components
                .iter()
                .map(|(name, rate4, compound)| crate::tax::types::TaxComponentSpec {
                    name: name.clone(),
                    rate: format!("{}.{:02}", rate4 / 100, rate4 % 100),
                    account_number: "2100".into(),
                    input_account_number: None,
                    offset_account_number: None,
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
                pack_id: None,
                pack_version: None,
                registration_id: None,
                effective_from: None,
                effective_to: None,
            };
            let out = compute_tax_str(&amount, &c, None).unwrap();
            let sum: Decimal = out.components.iter().map(|k| dec(&k.tax_amount)).sum();
            prop_assert_eq!(dec(&out.base_amount) + sum, dec(&out.gross_amount));
            prop_assert_eq!(dec(&out.gross_amount), round4(dec(&amount)));
            prop_assert!(dec(&out.base_amount) >= Decimal::ZERO);
            for comp in &out.components {
                prop_assert!(dec(&comp.tax_amount) >= Decimal::ZERO);
            }
        }
    }
}
