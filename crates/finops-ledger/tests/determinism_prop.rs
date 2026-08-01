//! Property-based test for property P9's determinism half.
//!
//! Validates: Requirements 1.4, 1.5, 1.6, 12.9
//!
//! Moved from `apps/ledger/src/determinism_prop.rs` (where it was Property 4,
//! validating Requirement 8.7) with its generator and its assertions carried
//! over unchanged.
//!
//! ∀ commands `c₁, c₂` with equal field values, `commit(c₁)` and `commit(c₂)`
//! return outcomes with identical field values.
//!
//! The generator draws arbitrary values for every command field, including
//! `expected_version` across the full `i32` range so that both the success path
//! (in-range) and the validation-failure path (out-of-range) are exercised —
//! determinism must hold on either branch.
//!
//! # The two mechanical adaptations
//!
//! As in `version_monotonicity_prop.rs`, and for the same reasons: the subject
//! is [`InProcessLedger`] reached through `Arc<dyn LedgerCore>` with a plain
//! [`CommitCommand`] rather than the crate-private `LedgerService` behind a
//! `tonic::Request`, and the four compared response fields become the three the
//! port carries — `is_success` → `success`, `dynamic_version` →
//! `aggregate_version`, and `execution_code`/`tracking_error` → the single
//! `error_details` the Legacy adapter already collapsed them onto. Comparing
//! `error_details` therefore covers both of the Legacy field comparisons it
//! replaces.

use std::sync::Arc;

use finops_ledger::{CommitCommand, CommitOutcome, InProcessLedger, LedgerCore};
use proptest::prelude::*;

/// Drive the async `commit` on a fresh single-threaded runtime and return the
/// outcome.
fn commit(cmd: CommitCommand) -> CommitOutcome {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("failed to build tokio runtime");

    let ledger: Arc<dyn LedgerCore> = Arc::new(InProcessLedger::new());
    rt.block_on(ledger.commit(cmd))
}

proptest! {
    /// P9, determinism: two commands carrying identical field values produce two
    /// outcomes whose fields are equal one-for-one.
    #[test]
    fn determinism_holds_for_identical_requests(
        tenant_id in any::<String>(),
        user_id in any::<String>(),
        command_type in any::<String>(),
        aggregate_id in any::<String>(),
        expected_version in any::<i32>(),
        raw_json_payload in any::<String>(),
    ) {
        let make = || CommitCommand {
            tenant_id: tenant_id.clone(),
            user_id: user_id.clone(),
            command_type: command_type.clone(),
            aggregate_id: aggregate_id.clone(),
            expected_version,
            raw_json_payload: raw_json_payload.clone(),
        };

        let r1 = commit(make());
        let r2 = commit(make());

        // Field-by-field equality of the two outcomes.
        prop_assert_eq!(r1.success, r2.success);
        prop_assert_eq!(r1.aggregate_version, r2.aggregate_version);
        prop_assert_eq!(r1.error_details, r2.error_details);
    }
}
