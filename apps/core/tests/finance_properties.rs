//! P02 — property checks on the finance verification harness's pure
//! contracts (no database required).
//!
//! * `expected_version` domain is exactly `0..=i32::MAX-1` — the harness's
//!   staged commits and raced commands all rely on that boundary.
//! * Run-scoped fixture names (`fin_t_*`, `fin_u_*`, `fin_silo_*`,
//!   `fin_cat_*`, `fin_pool_*`) are always SQL-safe identifiers — the same
//!   grammar the routing gate enforces.
//! * `CommitOutcome` constructors never fabricate state a race proof could
//!   misread.

use core_lib::identifiers::{assert_safe_schema_name, is_safe_schema_name};
use core_lib::ledger::command::{
    validate_expected_version, CommitOutcome, EXECUTION_CODE_VALIDATION_ERROR,
    MAX_EXPECTED_VERSION, MIN_EXPECTED_VERSION,
};
use proptest::prelude::*;

/// Spec convention: >=100 iterations, no deadline.
fn config() -> ProptestConfig {
    ProptestConfig::with_cases(256)
}

/// Independent reference grammar (same contract as `identifiers.rs`'s own
/// reference — kept local so this property stands alone).
fn reference_is_safe(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && (b[0].is_ascii_lowercase() || b[0] == b'_')
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

proptest! {
    #![proptest_config(config())]

    /// Property P02-A: the expected_version domain is exactly
    /// `MIN..=MAX`; out-of-range inputs yield the validation failure shape
    /// (no version computed, no writes implied).
    #[test]
    fn expected_version_domain_is_exact(v in any::<i32>()) {
        let in_range = (MIN_EXPECTED_VERSION..=MAX_EXPECTED_VERSION).contains(&v);
        prop_assert_eq!(validate_expected_version(v).is_ok(), in_range);
        if let Err(outcome) = validate_expected_version(v) {
            prop_assert!(!outcome.success);
            prop_assert_eq!(outcome.execution_code, EXECUTION_CODE_VALIDATION_ERROR);
            prop_assert_eq!(outcome.dynamic_version, 0, "failure never computes a version");
            prop_assert!(outcome.tracking_error.contains("expected_version"));
        }
    }

    /// Property P02-B: every run-scoped fixture name the harness generates
    /// is a SQL-safe identifier within the 63-byte NAMEDATALEN cap.
    #[test]
    fn harness_fixture_names_are_sql_safe(
        run in "[0-9a-f]{8}",
        seq in 0usize..10_000,
        prefix in prop::sample::select(vec!["fin_t", "fin_u", "fin_silo", "fin_cat", "fin_pool"]),
    ) {
        let name = format!("{prefix}_{run}_{seq}");
        prop_assert!(name.len() <= 63, "{name} exceeds NAMEDATALEN-1");
        prop_assert!(is_safe_schema_name(&name), "{name} rejected");
        prop_assert_eq!(assert_safe_schema_name(&name).unwrap(), name.as_str());
    }

    /// Property P02-C: fixture names can never smuggle an unsafe schema —
    /// the predicate and the reference grammar agree on arbitrary input.
    #[test]
    fn unsafe_names_are_always_rejected(name in ".*") {
        prop_assert_eq!(is_safe_schema_name(&name), reference_is_safe(&name));
        match assert_safe_schema_name(&name) {
            Ok(same) => prop_assert_eq!(same, name.as_str()),
            Err(_) => prop_assert!(!is_safe_schema_name(&name)),
        }
    }

    /// Property P02-D: a failure outcome never fabricates a version or a
    /// dedupe marker — race proofs assert loser shape.
    #[test]
    fn failure_outcome_never_fabricates_state(code in any::<i32>(), msg in ".*") {
        let outcome = CommitOutcome::failure(code, msg.clone());
        prop_assert!(!outcome.success);
        prop_assert_eq!(outcome.execution_code, code);
        prop_assert_eq!(outcome.dynamic_version, 0);
        prop_assert!(!outcome.deduplicated);
        prop_assert_eq!(outcome.tracking_error, msg);
    }

    /// Property P02-E: a dedupe outcome reports the prior version verbatim
    /// and is always a success with empty tracking_error.
    #[test]
    fn dedupe_outcome_reports_prior_version(version in 0i32..=MAX_EXPECTED_VERSION) {
        let outcome = CommitOutcome::deduplicated(version);
        prop_assert!(outcome.success);
        prop_assert!(outcome.deduplicated);
        prop_assert_eq!(outcome.dynamic_version, version);
        prop_assert!(outcome.tracking_error.is_empty());
    }
}
