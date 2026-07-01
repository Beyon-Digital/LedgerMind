//! Property-based test for Property 4: Determinism.
//!
//! Validates: Requirements 8.7
//!
//! ∀ requests `r₁, r₂` with equal field values, `commit_transaction(r₁)` and
//! `commit_transaction(r₂)` return responses with identical field values.
//!
//! The generator draws arbitrary values for every request field, including
//! `expected_version` across the full `i32` range so that both the success
//! path (in-range) and the validation-failure path (out-of-range) are
//! exercised — determinism must hold on either branch.
//!
//! This module is included into the crate root (see `main.rs`) under
//! `#[cfg(test)]`, so it can reach the crate-private `LedgerService` directly.

use proptest::prelude::*;
use tonic::Request;

use crate::ledger::core_ledger_engine_server::CoreLedgerEngine;
use crate::ledger::CommitTransactionRequest;
use crate::LedgerService;

/// Drive the async `commit_transaction` on a fresh single-threaded runtime and
/// return the unwrapped response.
fn commit(req: CommitTransactionRequest) -> crate::ledger::CommitTransactionResponse {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("failed to build tokio runtime");

    rt.block_on(LedgerService::default().commit_transaction(Request::new(req)))
        .expect("commit_transaction should not return a gRPC Status error")
        .into_inner()
}

proptest! {
    /// Property 4: two requests carrying identical field values produce two
    /// responses whose fields are equal one-for-one.
    #[test]
    fn determinism_holds_for_identical_requests(
        tenant_id in any::<String>(),
        user_id in any::<String>(),
        command_type in any::<String>(),
        aggregate_id in any::<String>(),
        expected_version in any::<i32>(),
        raw_json_payload in any::<String>(),
    ) {
        let make = || CommitTransactionRequest {
            tenant_id: tenant_id.clone(),
            user_id: user_id.clone(),
            command_type: command_type.clone(),
            aggregate_id: aggregate_id.clone(),
            expected_version,
            raw_json_payload: raw_json_payload.clone(),
        };

        let r1 = commit(make());
        let r2 = commit(make());

        // Field-by-field equality of the two responses.
        prop_assert_eq!(r1.is_success, r2.is_success);
        prop_assert_eq!(r1.execution_code, r2.execution_code);
        prop_assert_eq!(r1.dynamic_version, r2.dynamic_version);
        prop_assert_eq!(r1.tracking_error, r2.tracking_error);
    }
}
