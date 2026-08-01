//! The default [`LedgerCore`] implementation: the ported `apps/ledger` stub.
//!
//! # What this is, and what it deliberately is not
//!
//! The Legacy `apps/ledger` gRPC service never touched an event store. Its
//! `commit_transaction` was a *deterministic, side-effect-free stub*: it ran an
//! optimistic-concurrency validation gate and, on success, computed
//! `expected_version + 1`. `rebuild_projections` reported immediate completion
//! because there was no stream to replay.
//!
//! [`InProcessLedger`] is that same stub, moved across the port boundary and
//! nothing more. Absorbing the service into the unified backend is a
//! *transport* change (Requirement 1.3), so the domain behaviour is carried
//! over verbatim rather than advanced. Building the real event store is a
//! separate, later concern; conflating it with the absorption would make any
//! behavioural regression indistinguishable from an intentional change.
//!
//! Consequences of "verbatim" that are load-bearing rather than incidental:
//!
//! - **The struct is stateless.** A unit struct, not a handle to a store. Two
//!   `InProcessLedger` values are interchangeable, so `commit` needs no `&mut
//!   self`, no lock, and no interior mutability. The determinism property (P9)
//!   holds trivially *because* there is no state to carry between calls, which
//!   is exactly what the ported stub guaranteed.
//! - **The rejection message is byte-for-byte the Legacy string.** The
//!   golden-corpus comparison (gate P12) diffs Legacy against unified output,
//!   and `error_details` is user-visible through the GraphQL
//!   `TransactionStatus.errorDetails` field. Rewording it — even to something
//!   clearer — would register as a behavioural diff. The format string is
//!   therefore reproduced unchanged from `apps/ledger/src/main.rs`.
//! - **No transport timeout.** The Legacy caller wrapped the RPC in a 5-second
//!   channel-readiness wait and a 5-second deadline. There is no channel here,
//!   so there is nothing to wait for and nothing to abandon; see the module
//!   documentation on [`crate::port`] for why that absence is the fix for the
//!   Legacy event-loop stall (Requirement 1.17) rather than a dropped feature.
//!
//! # The `async fn`s that never await
//!
//! Both methods are `async` yet contain no `.await`. That is the port's
//! signature obligation, not an oversight: callers hold `Arc<dyn LedgerCore>`
//! and must be able to swap in a genuinely-awaiting event-store implementation
//! without touching a single call site. The futures returned here resolve on
//! first poll, so the async machinery costs the caller nothing today while
//! keeping the seam open for tomorrow.

use crate::port::{
    CommitCommand, CommitOutcome, LedgerCore, MAX_EXPECTED_VERSION, MIN_EXPECTED_VERSION,
    RebuildOutcome,
};

/// The in-process ledger core carrying the ported `apps/ledger` stub semantics.
///
/// Constructed with [`InProcessLedger::new`] or [`Default`], then shared as
/// `Arc<dyn LedgerCore>`. It is a zero-sized unit struct: cloning it is free and
/// concurrent `commit` calls cannot contend, because there is no state to
/// contend over.
///
/// ```
/// use std::sync::Arc;
///
/// use finops_ledger::{CommitCommand, CommitOutcome, InProcessLedger, LedgerCore};
///
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// let ledger: Arc<dyn LedgerCore> = Arc::new(InProcessLedger::new());
///
/// let outcome = ledger
///     .commit(CommitCommand {
///         expected_version: 41,
///         ..CommitCommand::default()
///     })
///     .await;
/// assert_eq!(outcome, CommitOutcome::accepted(42));
///
/// let rejected = ledger
///     .commit(CommitCommand {
///         expected_version: -1,
///         ..CommitCommand::default()
///     })
///     .await;
/// assert!(!rejected.success);
/// assert_eq!(rejected.aggregate_version, 0);
/// # });
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InProcessLedger;

impl InProcessLedger {
    /// Builds the ledger. Equivalent to [`Default::default`]; there is no
    /// configuration because the stub has no dependencies.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Renders the Legacy validation-rejection message for `expected_version`.
    ///
    /// Kept as a named function so the one string that gate P12 compares
    /// byte-for-byte has exactly one definition. The format is reproduced from
    /// the Legacy service's `tracking_error`; the bounds are interpolated from
    /// the shared constants so the message can never drift from the gate that
    /// produces it.
    fn out_of_range_details(expected_version: i32) -> String {
        format!(
            "expected_version {expected_version} is outside the valid range \
             {MIN_EXPECTED_VERSION}..={MAX_EXPECTED_VERSION}"
        )
    }
}

#[async_trait::async_trait]
impl LedgerCore for InProcessLedger {
    /// Validates `cmd.expected_version` and, on success, reports
    /// `expected_version + 1`.
    ///
    /// The validation gate rejects anything below [`MIN_EXPECTED_VERSION`] or
    /// above [`MAX_EXPECTED_VERSION`]. The upper bound is what makes the
    /// success path's `+ 1` total over every accepted input: `i32::MAX` is
    /// excluded precisely because incrementing it would overflow the proto's
    /// `int32` field (Requirements 1.4, 1.5).
    ///
    /// No field other than `expected_version` is inspected. `raw_json_payload`
    /// in particular is never parsed — the monetary pass-through contract
    /// requires the client's digits to survive the round trip untouched, and
    /// the surest way to honour that is to not look at them.
    async fn commit(&self, cmd: CommitCommand) -> CommitOutcome {
        // Failure path first, and it returns before computing anything: a
        // rejected command must leave no version derived from it. `rejected`
        // zeroes `aggregate_version` for the same reason.
        if cmd.expected_version < MIN_EXPECTED_VERSION
            || cmd.expected_version > MAX_EXPECTED_VERSION
        {
            return CommitOutcome::rejected(Self::out_of_range_details(cmd.expected_version));
        }

        // Success path. The gate above guarantees this addition cannot
        // overflow, so plain `+ 1` is correct rather than merely convenient.
        CommitOutcome::accepted(cmd.expected_version + 1)
    }

    /// Reports immediate completion with zero events reprocessed.
    ///
    /// Both arguments are ignored: the stub has no event stream, so the outcome
    /// cannot depend on which aggregate was named. Completion is reported
    /// unconditionally rather than only for known aggregates, matching the
    /// Legacy service exactly (Requirement 1.6).
    async fn rebuild(&self, _tenant_id: &str, _aggregate_id: &str) -> RebuildOutcome {
        RebuildOutcome {
            complete: true,
            total_events_reprocessed: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every commit assertion goes through the trait object rather than the
    /// concrete type, because that is how the server holds the ledger. A method
    /// that only resolved inherently would pass a direct-call test and still
    /// break the real caller.
    async fn commit_via_port(cmd: CommitCommand) -> CommitOutcome {
        let ledger: std::sync::Arc<dyn LedgerCore> = std::sync::Arc::new(InProcessLedger::new());
        ledger.commit(cmd).await
    }

    fn command_with_version(expected_version: i32) -> CommitCommand {
        CommitCommand {
            expected_version,
            ..CommitCommand::default()
        }
    }

    #[tokio::test]
    async fn commit_increments_the_version_on_a_valid_command() {
        let outcome = commit_via_port(CommitCommand {
            tenant_id: "tenant-1".to_string(),
            user_id: "user-1".to_string(),
            command_type: "BookManualJournalEntry".to_string(),
            aggregate_id: "agg-1".to_string(),
            expected_version: 41,
            raw_json_payload: "{}".to_string(),
        })
        .await;

        assert_eq!(outcome, CommitOutcome::accepted(42));
    }

    #[tokio::test]
    async fn commit_accepts_the_lower_boundary() {
        let outcome = commit_via_port(command_with_version(MIN_EXPECTED_VERSION)).await;

        assert!(outcome.success);
        assert_eq!(outcome.aggregate_version, 1);
        assert_eq!(outcome.error_details, None);
    }

    #[tokio::test]
    async fn commit_accepts_the_upper_boundary_without_overflowing() {
        // The bound exists exactly so this increment stays inside `i32`.
        let outcome = commit_via_port(command_with_version(MAX_EXPECTED_VERSION)).await;

        assert!(outcome.success);
        assert_eq!(outcome.aggregate_version, i32::MAX);
    }

    #[tokio::test]
    async fn commit_rejects_one_step_below_the_lower_boundary() {
        let outcome = commit_via_port(command_with_version(MIN_EXPECTED_VERSION - 1)).await;

        assert!(!outcome.success);
        assert!(
            !outcome
                .error_details
                .expect("a rejection carries details")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn commit_rejects_one_step_above_the_upper_boundary() {
        // `i32::MAX` is rejected because `+ 1` would overflow the wire type.
        let outcome = commit_via_port(command_with_version(i32::MAX)).await;

        assert!(!outcome.success);
        assert!(
            !outcome
                .error_details
                .expect("a rejection carries details")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn commit_rejects_the_extreme_negative_version() {
        // The far end of the invalid range must be rejected just like a single
        // step out of it.
        let outcome = commit_via_port(command_with_version(i32::MIN)).await;

        assert!(!outcome.success);
    }

    #[tokio::test]
    async fn a_rejected_commit_advances_no_version() {
        // The failure path must not compute or surface a next version.
        let outcome = commit_via_port(command_with_version(-1)).await;

        assert!(!outcome.success);
        assert_eq!(
            outcome.aggregate_version, 0,
            "the failure path must not compute or advance a version"
        );
    }

    #[tokio::test]
    async fn the_rejection_message_is_the_legacy_string_verbatim() {
        // Gate P12 diffs this text against the Legacy corpus, and it reaches
        // clients through `TransactionStatus.errorDetails`. Pinned literally so
        // a reword cannot slip through as a passing change.
        let outcome = commit_via_port(command_with_version(-1)).await;

        assert_eq!(
            outcome.error_details.as_deref(),
            Some("expected_version -1 is outside the valid range 0..=2147483646")
        );
    }

    #[tokio::test]
    async fn the_rejection_message_names_the_offending_input() {
        let outcome = commit_via_port(command_with_version(i32::MAX)).await;
        let details = outcome.error_details.expect("a rejection carries details");

        assert!(details.contains("expected_version"));
        assert!(details.contains(&i32::MAX.to_string()));
    }

    #[tokio::test]
    async fn commit_ignores_every_field_but_the_version() {
        // Only `expected_version` is inspected, so two commands differing in
        // all other fields must produce the same outcome.
        let first = commit_via_port(CommitCommand {
            tenant_id: "tenant-a".to_string(),
            user_id: "user-a".to_string(),
            command_type: "BookManualJournalEntry".to_string(),
            aggregate_id: "agg-a".to_string(),
            expected_version: 7,
            raw_json_payload: r#"{"amount":"0000012.50"}"#.to_string(),
        })
        .await;
        let second = commit_via_port(CommitCommand {
            tenant_id: "tenant-b".to_string(),
            user_id: "user-b".to_string(),
            command_type: "SomethingElse".to_string(),
            aggregate_id: "agg-b".to_string(),
            expected_version: 7,
            raw_json_payload: String::new(),
        })
        .await;

        assert_eq!(first, second);
        assert_eq!(first, CommitOutcome::accepted(8));
    }

    #[tokio::test]
    async fn repeated_identical_commits_produce_identical_outcomes() {
        // The example-level companion to property P9's determinism half, on
        // both branches. The stub is stateless, so no call can influence the
        // next.
        for version in [MIN_EXPECTED_VERSION, 41, MAX_EXPECTED_VERSION, -1, i32::MAX] {
            let first = commit_via_port(command_with_version(version)).await;
            let second = commit_via_port(command_with_version(version)).await;

            assert_eq!(first, second, "commit must be deterministic at {version}");
        }
    }

    #[tokio::test]
    async fn commits_are_independent_across_a_shared_ledger() {
        // One `Arc` serving many calls, since that is the deployed shape: an
        // earlier commit must not shift a later one's result.
        let ledger: std::sync::Arc<dyn LedgerCore> = std::sync::Arc::new(InProcessLedger::new());

        let first = ledger.commit(command_with_version(10)).await;
        let rejected = ledger.commit(command_with_version(-5)).await;
        let second = ledger.commit(command_with_version(10)).await;

        assert_eq!(first, CommitOutcome::accepted(11));
        assert!(!rejected.success);
        assert_eq!(second, first, "a prior commit leaves no residue");
    }

    #[tokio::test]
    async fn rebuild_reports_completion_with_zero_events() {
        let ledger = InProcessLedger::new();

        let outcome = ledger.rebuild("tenant-1", "agg-1").await;

        assert_eq!(
            outcome,
            RebuildOutcome {
                complete: true,
                total_events_reprocessed: 0,
            }
        );
    }

    #[tokio::test]
    async fn rebuild_reports_completion_for_empty_identifiers() {
        // Completion is unconditional: there is no stream to replay, so the
        // outcome cannot depend on which aggregate was named.
        let ledger = InProcessLedger::new();

        let outcome = ledger.rebuild("", "").await;

        assert!(outcome.complete);
        assert_eq!(outcome.total_events_reprocessed, 0);
    }

    #[test]
    fn the_ledger_is_zero_sized_and_needs_no_configuration() {
        // Statelessness is the load-bearing property behind determinism, so
        // pin it: a future field would make this fail loudly.
        assert_eq!(std::mem::size_of::<InProcessLedger>(), 0);
    }

    #[test]
    fn the_two_constructors_agree() {
        // `Default` is reached through a generic so this asserts the trait is
        // actually implemented, not merely that an inherent name resolves.
        fn build<T: Default>() -> T {
            T::default()
        }

        assert_eq!(InProcessLedger::new(), build::<InProcessLedger>());
    }
}
