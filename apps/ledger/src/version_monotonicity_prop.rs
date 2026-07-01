//! Property-based test for Property 3: Version monotonicity (stub).
//!
//! Validates: Requirements 8.4, 8.5
//!
//! For an arbitrary in-range `expected_version`, `commit_transaction` must
//! return `dynamic_version = expected_version + 1` with the dummy success
//! fields set (`is_success = true`, `execution_code = 0`, `tracking_error = ""`).
//!
//! This module is included into the crate root (see `main.rs`) under
//! `#[cfg(test)]`, so it can reach the crate-private `LedgerService` and the
//! version-range constants directly.

use proptest::prelude::*;
use tonic::Request;

use crate::ledger::core_ledger_engine_server::CoreLedgerEngine;
use crate::ledger::CommitTransactionRequest;
use crate::{LedgerService, MAX_EXPECTED_VERSION, MIN_EXPECTED_VERSION};

proptest! {
    /// Property 3: for every valid in-range `expected_version`, the response
    /// increments the version by exactly one and reports success.
    #[test]
    fn version_monotonicity_holds_for_in_range_versions(
        expected_version in MIN_EXPECTED_VERSION..=MAX_EXPECTED_VERSION,
    ) {
        // `commit_transaction` is an async trait method, so drive it on a
        // lightweight single-threaded runtime per generated case.
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("failed to build tokio runtime");

        let svc = LedgerService::default();
        let req = Request::new(CommitTransactionRequest {
            expected_version,
            ..Default::default()
        });

        let resp = rt
            .block_on(svc.commit_transaction(req))
            .expect("commit_transaction should not return a gRPC Status error")
            .into_inner();

        // Monotonicity: next version is exactly one past the expected version.
        prop_assert_eq!(resp.dynamic_version, expected_version + 1);

        // Success fields (Requirement 8.5).
        prop_assert!(resp.is_success);
        prop_assert_eq!(resp.execution_code, 0);
        prop_assert_eq!(resp.tracking_error, "");
    }
}
