//! Journal entry validation — pure, deterministic, money-safe.
//!
//! Rules (Req 1.2): at least one line; every amount parses as a non-negative
//! `Decimal`; a line is one-sided (debit XOR credit may be non-zero, not
//! both, never neither… a zero-both line is allowed but inert); total debits
//! must equal total credits exactly.

use rust_decimal::Decimal;
use std::str::FromStr;

use super::types::JournalEntrySpec;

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

/// Parse one Monetary_String into a non-negative `Decimal`.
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
    Ok(value)
}

/// Validate a journal spec; on success return it unchanged.
///
/// A fully zero line is permitted (inert) to keep parity with the permissive
/// projection; the balance check uses exact `Decimal` sums.
pub fn validate_journal_entry(
    spec: &JournalEntrySpec,
) -> Result<JournalEntrySpec, JournalValidationError> {
    if spec.lines.is_empty() {
        return Err(JournalValidationError::new(
            "lines",
            "journal entry requires at least one line",
        ));
    }

    let mut total_debits = Decimal::ZERO;
    let mut total_credits = Decimal::ZERO;
    for (index, line) in spec.lines.iter().enumerate() {
        if line.account_number.trim().is_empty() {
            return Err(JournalValidationError::new(
                format!("lines[{index}].account_number"),
                "account_number must not be empty",
            ));
        }
        let debit = parse_amount(
            &format!("lines[{index}].debit_amount"),
            if line.debit_amount.is_empty() {
                "0"
            } else {
                &line.debit_amount
            },
        )?;
        let credit = parse_amount(
            &format!("lines[{index}].credit_amount"),
            if line.credit_amount.is_empty() {
                "0"
            } else {
                &line.credit_amount
            },
        )?;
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
        total_debits += debit;
        total_credits += credit;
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
    Ok(spec.clone())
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
    fn rejects_empty_entry() {
        let err = validate_journal_entry(&spec(vec![])).unwrap_err();
        assert_eq!(err.field, "lines");
    }

    #[test]
    fn rejects_two_sided_line() {
        let err = validate_journal_entry(&spec(vec![line("1000", "5", "5")])).unwrap_err();
        assert!(err.message.contains("both a debit and a credit"));
    }

    #[test]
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
