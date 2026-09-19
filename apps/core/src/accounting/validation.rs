//! Journal entry validation — pure, deterministic, money-safe.
//!
//! Rules (Req 1.2): at least one line; every amount parses as a non-negative
//! `Decimal`; a line is one-sided (debit XOR credit may be non-zero, not
//! both, never neither… a zero-both line is allowed but inert); total debits
//! must equal total credits exactly.

use rust_decimal::{Decimal, RoundingStrategy};
use std::str::FromStr;

use super::types::JournalEntrySpec;

/// 4dp half-even quantization — every amount is validated AND stored at
/// `NUMERIC(28,4)` scale, so what the balance check compares is byte-for-byte
/// what Postgres persists (rounding is not distributive across lines).
fn quantize(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven)
}

/// One validation failure, self-describing for the `BAD_USER_INPUT` envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalValidationError {
    pub field: String,
    pub message: String,
}

impl JournalValidationError {
    fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for JournalValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for JournalValidationError {}

/// `NUMERIC(28,4)` domain bound: 28 significant digits, 4 fractional →
/// |v| < 10^24. Values outside can still parse as `Decimal` but never store.
fn in_domain(v: Decimal) -> bool {
    v.abs() < Decimal::from(1_000_000_000_000_000_000_000_000u128)
}

/// Parse one Monetary_String into a non-negative, domain-bounded `Decimal`.
fn parse_amount(field: &str, raw: &str) -> Result<Decimal, JournalValidationError> {
    let value = Decimal::from_str(raw.trim()).map_err(|e| {
        JournalValidationError::new(field, format!("amount {raw:?} is not a decimal ({e})"))
    })?;
    if value < Decimal::ZERO {
        return Err(JournalValidationError::new(
            field,
            format!("amount {raw:?} must be non-negative"),
        ));
    }
    if !in_domain(value) {
        return Err(JournalValidationError::new(
            field,
            format!("amount {raw:?} exceeds the NUMERIC(28,4) domain"),
        ));
    }
    Ok(value)
}

/// Validate a journal spec; on success return it with every amount rewritten
/// to the canonical 4dp Monetary_String form.
///
/// A fully zero line is permitted (inert) to keep parity with the permissive
/// projection; the balance check uses exact `Decimal` sums quantized to the
/// stored `NUMERIC(28,4)` scale.
pub fn validate_journal_entry(
    spec: &JournalEntrySpec,
) -> Result<JournalEntrySpec, JournalValidationError> {
    if spec.lines.is_empty() {
        return Err(JournalValidationError::new(
            "lines",
            "journal entry requires at least one line",
        ));
    }

    let mut normalized = spec.clone();
    let mut total_debits = Decimal::ZERO;
    let mut total_credits = Decimal::ZERO;
    for (index, line) in spec.lines.iter().enumerate() {
        if line.account_number.trim().is_empty() {
            return Err(JournalValidationError::new(
                format!("lines[{index}].account_number"),
                "account_number must not be empty",
            ));
        }
        let debit = quantize(parse_amount(
            &format!("lines[{index}].debit_amount"),
            if line.debit_amount.is_empty() {
                "0"
            } else {
                &line.debit_amount
            },
        )?);
        let credit = quantize(parse_amount(
            &format!("lines[{index}].credit_amount"),
            if line.credit_amount.is_empty() {
                "0"
            } else {
                &line.credit_amount
            },
        )?);
        // Rewrite the amounts to the exact stored Monetary_String form so the
        // committed payload carries the same 4dp values that were balanced.
        normalized.lines[index].debit_amount = crate::render::format_money(&debit);
        normalized.lines[index].credit_amount = crate::render::format_money(&credit);
        // Canonical account_number — one representation across validation,
        // hashing, payload, and projection (whitespace variants would fork
        // the deterministic account stream).
        normalized.lines[index].account_number = line.account_number.trim().to_string();
        if debit > Decimal::ZERO && credit > Decimal::ZERO {
            return Err(JournalValidationError::new(
                format!("lines[{index}]"),
                "a line cannot carry both a debit and a credit",
            ));
        }
        if let Some(account_type) = &line.account_type {
            if super::types::AccountType::parse(account_type).is_none() {
                return Err(JournalValidationError::new(
                    format!("lines[{index}].account_type"),
                    format!(
                        "unknown account_type {account_type:?}; expected one of \
                         ASSET, LIABILITY, EQUITY, REVENUE, EXPENSE"
                    ),
                ));
            }
        }
        total_debits = total_debits.checked_add(debit).ok_or_else(|| {
            JournalValidationError::new(
                "lines",
                "total debits overflow the NUMERIC(28,4) domain",
            )
        })?;
        total_credits = total_credits.checked_add(credit).ok_or_else(|| {
            JournalValidationError::new(
                "lines",
                "total credits overflow the NUMERIC(28,4) domain",
            )
        })?;
    }

    if total_debits != total_credits {
        return Err(JournalValidationError::new(
            "lines",
            format!(
                "journal entry is unbalanced: total debits {} != total credits {}",
                crate::render::format_money(&total_debits),
                crate::render::format_money(&total_credits),
            ),
        ));
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn config() -> ProptestConfig {
        ProptestConfig::with_cases(128)
    }

    fn line(account: &str, debit: &str, credit: &str) -> super::super::types::JournalLineSpec {
        super::super::types::JournalLineSpec {
            account_number: account.to_string(),
            debit_amount: debit.to_string(),
            credit_amount: credit.to_string(),
            account_name: None,
            account_type: None,
            tax: None,
        }
    }

    fn spec(lines: Vec<super::super::types::JournalLineSpec>) -> JournalEntrySpec {
        JournalEntrySpec {
            description: "t".to_string(),
            value_date: "2026-01-01".to_string(),
            lines,
        }
    }

    #[test]
    // Validates: Requirements 1.2
    fn rejects_empty_entry() {
        let err = validate_journal_entry(&spec(vec![])).unwrap_err();
        assert_eq!(err.field, "lines");
    }

    #[test]
    // Validates: Requirements 1.2
    fn rejects_two_sided_line() {
        let err = validate_journal_entry(&spec(vec![line("1000", "5", "5")])).unwrap_err();
        assert!(err.message.contains("both a debit and a credit"));
    }

    #[test]
    // Validates: Requirements 1.2
    fn sub_scale_rounding_cannot_launder_imbalance() {
        // Regression (PR review): two 0.00005 debits vs one 0.00010 credit
        // balanced pre-storage but NUMERIC(28,4) rounds each line to 0.0001 —
        // validation must see the STORED (quantized) totals and reject.
        let entry = spec(vec![
            line("1000", "0.00005", "0"),
            line("1000", "0.00005", "0"),
            line("4000", "0", "0.00010"),
        ]);
        let err = validate_journal_entry(&entry).unwrap_err();
        assert!(err.message.contains("unbalanced"), "{err}");
    }

    #[test]
    // Validates: Requirements 1.2
    fn accepts_sub_scale_input_that_stays_balanced_after_quantization() {
        let entry = spec(vec![
            line("1000", "0.00006", "0"),
            line("4000", "0", "0.0001"),
        ]);
        let ok = validate_journal_entry(&entry).unwrap();
        assert_eq!(ok.lines[0].debit_amount, "0.0001");
        assert_eq!(ok.lines[1].credit_amount, "0.0001");
    }

    #[test]
    // Validates: Requirements 1.2
    fn rejects_negative_and_nondecimal_amounts() {
        for bad in ["-1", "abc", "1.2.3"] {
            let err =
                validate_journal_entry(&spec(vec![line("1000", bad, "0")])).unwrap_err();
            assert!(err.field.contains("debit_amount"), "{bad}: {err}");
        }
    }

    // Property: balanced two-line specs always validate; symmetric imbalance
    // always fails — the debit/credit totals appear in the message.
    // Validates: Requirements 1.2
    proptest! {
        #![proptest_config(config())]

        #[test]
        fn balanced_pairs_always_pass(
            cents in 0u64..1_000_000u64,
        ) {
            let amount = format!("{}.{:04}", cents / 10_000, cents % 10_000);
            let entry = spec(vec![
                line("1000", &amount, "0"),
                line("4000", "0", &amount),
            ]);
            prop_assert!(validate_journal_entry(&entry).is_ok());
        }

        #[test]
        fn any_imbalance_fails_naming_totals(
            a in 1u64..1_000_000u64,
            b in 1u64..1_000_000u64,
        ) {
            prop_assume!(a != b);
            let da = format!("{}.{:04}", a / 10_000, a % 10_000);
            let dc = format!("{}.{:04}", b / 10_000, b % 10_000);
            let entry = spec(vec![
                line("1000", &da, "0"),
                line("4000", "0", &dc),
            ]);
            let err = validate_journal_entry(&entry).unwrap_err();
            prop_assert!(err.message.contains("unbalanced"), "{err}");
        }
    }
}
