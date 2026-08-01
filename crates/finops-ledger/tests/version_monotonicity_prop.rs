//! Property-based test for property P9's monotonicity half.
//!
//! Validates: Requirements 1.4, 1.5, 1.6, 12.9
//!
//! Moved from `apps/ledger/src/version_monotonicity_prop.rs` (where it was
//! Property 3, validating Requirements 8.4, 8.5) with its generator and its
//! assertions carried over unchanged. Absorbing the ledger is a transport
//! change, so the proof has to survive the move intact rather than be rewritten
//! alongside it.
//!
//! For an arbitrary in-range `expected_version`, `commit` must return
//! `aggregate_version = expected_version + 1` with the success fields set
//! (`success = true`, no `error_details`).
//!
//! # The two mechanical adaptations
//!
//! Nothing about *what* is asserted changed; two things about *how* it is
//! reached did, both forced by the port boundary this crate now presents:
//!
//! 1. **The subject.** The Legacy test called the crate-private `LedgerService`
//!    through the tonic-generated `CoreLedgerEngine` trait, wrapping the request
//!    in `tonic::Request`. Here the subject is [`InProcessLedger`] reached
//!    through `Arc<dyn LedgerCore>` — the shape the server actually holds — and
//!    the request is a plain [`CommitCommand`]. `commit` returns
//!    [`CommitOutcome`] directly rather than `Result<Response<_>, Status>`, so
//!    the Legacy `.expect("… should not return a gRPC Status error")` has no
//!    counterpart: the port is total over the ledger's failure modes.
//! 2. **The field names.** The Legacy adapter already collapsed the response's
//!    four fields onto the three of `LedgerCommitResult`, and `CommitOutcome`
//!    mirrors that collapse (see `src/port.rs`). So `dynamic_version` reads as
//!    `aggregate_version`, `is_success` as `success`, and the pair
//!    `execution_code == 0` / `tracking_error == ""` as `error_details == None`
//!    — one assertion where Legacy had two, because the port carries one field
//!    where the wire carried two.
//!
//! The `expected_version` generator, the `+ 1` expectation, and the success
//! expectation are byte-for-byte the Legacy ones.

use std::sync::Arc;

use finops_ledger::{
    CommitCommand, CommitOutcome, InProcessLedger, LedgerCore, MAX_EXPECTED_VERSION,
    MIN_EXPECTED_VERSION,
};
use proptest::prelude::*;

/// Drive the async `commit` on a fresh single-threaded runtime and return the
/// outcome.
///
/// `commit` is an async trait method, so — exactly as in the Legacy test — it is
/// driven on a lightweight per-case runtime. The ledger is reached through
/// `Arc<dyn LedgerCore>` because that is how the server holds it.
fn commit(cmd: CommitCommand) -> CommitOutcome {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("failed to build tokio runtime");

    let ledger: Arc<dyn LedgerCore> = Arc::new(InProcessLedger::new());
    rt.block_on(ledger.commit(cmd))
}

proptest! {
    /// P9, monotonicity: for every valid in-range `expected_version`, the
    /// outcome increments the version by exactly one and reports success.
    #[test]
    fn version_monotonicity_holds_for_in_range_versions(
        expected_version in MIN_EXPECTED_VERSION..=MAX_EXPECTED_VERSION,
    ) {
        let outcome = commit(CommitCommand {
            expected_version,
            ..CommitCommand::default()
        });

        // Monotonicity: next version is exactly one past the expected version.
        prop_assert_eq!(outcome.aggregate_version, expected_version + 1);

        // Success fields (Requirement 1.4).
        prop_assert!(outcome.success);
        prop_assert_eq!(outcome.error_details, None);
    }

    /// P9, rejection: for every out-of-range `expected_version`, the outcome is
    /// a failure carrying non-empty details.
    ///
    /// The Legacy pair only ever *drew* out-of-range versions — the determinism
    /// generator spans the full `i32` range — without asserting what the
    /// failure branch returns. P9 states that clause explicitly (Requirement
    /// 1.5), so it is asserted here rather than left implied. The generator is
    /// the exact complement of the in-range one above, so between them the two
    /// cases partition `i32`.
    #[test]
    fn out_of_range_versions_are_rejected_with_non_empty_details(
        expected_version in prop_oneof![
            i32::MIN..MIN_EXPECTED_VERSION,
            (MAX_EXPECTED_VERSION + 1)..=i32::MAX,
        ],
    ) {
        let outcome = commit(CommitCommand {
            expected_version,
            ..CommitCommand::default()
        });

        prop_assert!(!outcome.success);
        prop_assert_eq!(
            outcome.aggregate_version, 0,
            "a rejected command advances no version"
        );
        let details = outcome
            .error_details
            .expect("a rejection carries details");
        prop_assert!(!details.is_empty());
    }
}
