//! The `LedgerCore` port boundary.
//!
//! This module is the seam that replaces the Legacy cross-language gRPC hop.
//! `ledger_client.commit_transaction` was already an injectable seam on the
//! Python side — `command_gate.py` accepts it as `commit_fn` — so the trait
//! declared here substitutes for the RPC at exactly that point and nothing
//! upstream of the seam has to change.
//!
//! # Field-set fidelity
//!
//! The two command/outcome types are deliberately *not* redesigned. They mirror
//! the frozen wire and adapter contracts field-for-field so that the GraphQL
//! `TransactionStatus` mapping is untouched (Requirement 1.7):
//!
//! | Port type | Mirrors |
//! |---|---|
//! | [`CommitCommand`] | `ledger.proto` `CommitTransactionRequest` (6 fields) |
//! | [`CommitOutcome`] | Legacy `LedgerCommitResult` (3 fields) |
//! | [`RebuildOutcome`] | `ledger.proto` `RebuildResponse` (2 fields) |
//!
//! Note the asymmetry, which is inherited rather than introduced:
//! [`CommitCommand`] mirrors the *request message*, while [`CommitOutcome`]
//! mirrors the *adapter-side result* rather than `CommitTransactionResponse`.
//! The Legacy client already collapsed the response's four fields onto three —
//! `is_success` → `success`, `dynamic_version` → `aggregate_version` (zeroed on
//! failure), and `execution_code`/`tracking_error` → a single non-empty
//! `error_details` string. Preserving that collapse here is what keeps the
//! GraphQL mapping unchanged.
//!
//! # No transport timeout in the port
//!
//! The Legacy path enforced a 5-second channel-readiness wait and a 5-second
//! RPC deadline (`CONNECT_TIMEOUT_SECONDS`, `RPC_DEADLINE_SECONDS`). Those are
//! properties of a *network transport*, not of the ledger contract. The default
//! implementation of this port is in-process, so no channel can be half-open
//! and no deadline is meaningful; the timeout is therefore deliberately absent
//! from the port rather than carried over. That absence is the fix for the
//! Legacy event-loop stall (Requirement 1.17): a ledger fault can no longer
//! block concurrent request processing, because there is nothing to block on.
//! The tonic surface, where a deadline *would* be meaningful again, lives
//! behind the non-default `grpc` feature.
//!
//! # Carried-over deviation D9
//!
//! The PRD specifies the optimistic-concurrency version range as
//! `0..=i64::MAX-1`, while `ledger.proto` types `expected_version` as `int32`.
//! That pre-existing mismatch is **not** fixed here: widening the field would
//! break the frozen proto contract. The port keeps `i32` and honours the same
//! "max value minus one" semantics inside the wire type's range.

use std::fmt;

/// Inclusive lower bound for a valid [`CommitCommand::expected_version`].
///
/// Ported verbatim from the Legacy ledger service.
pub const MIN_EXPECTED_VERSION: i32 = 0;

/// Inclusive upper bound for a valid [`CommitCommand::expected_version`].
///
/// The bound is `i32::MAX - 1` rather than `i32::MAX` so that the success path's
/// `expected_version + 1` can never overflow the wire type. This mirrors the
/// PRD's `i64::MAX - 1` semantics within the `int32` field the proto actually
/// declares (deviation D9).
pub const MAX_EXPECTED_VERSION: i32 = i32::MAX - 1;

/// Non-zero `execution_code` reported when a commit fails validation.
///
/// The port's [`CommitOutcome`] does not carry an execution code — the Legacy
/// adapter folded it into `error_details` — but the constant is retained
/// because the `grpc` feature's `CommitTransactionResponse` still populates
/// that field, and it must keep reporting the same value.
pub const EXECUTION_CODE_VALIDATION_ERROR: i32 = 1;

/// A command to append to the event store with optimistic concurrency.
///
/// Mirrors `ledger.proto`'s `CommitTransactionRequest` field-for-field and in
/// declaration order. `raw_json_payload` is opaque to the ledger: the GraphQL
/// layer serializes client-supplied monetary amounts into it verbatim as
/// strings, and nothing on this path parses them numerically.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommitCommand {
    /// The active tenant the command is scoped to (proto field 1).
    pub tenant_id: String,
    /// The acting user, i.e. the token subject (proto field 2).
    pub user_id: String,
    /// The domain command name, e.g. `"BookManualJournalEntry"` (proto field 3).
    pub command_type: String,
    /// The target aggregate's identifier (proto field 4).
    pub aggregate_id: String,
    /// The optimistic-concurrency version the caller expects (proto field 5).
    ///
    /// `i32` per the proto contract — carried-over deviation D9, deliberately
    /// not widened. Valid values lie in
    /// [`MIN_EXPECTED_VERSION`]`..=`[`MAX_EXPECTED_VERSION`].
    pub expected_version: i32,
    /// The opaque, string-encoded command payload (proto field 6).
    pub raw_json_payload: String,
}

/// The outcome of a commit, shaped exactly like the Legacy `LedgerCommitResult`.
///
/// This type is total over the ledger's failure modes: a commit reports failure
/// through the returned value and never through an error or panic, which is why
/// [`LedgerCore::commit`] has no `Result` in its signature. The GraphQL layer
/// depends on that totality — every failure becomes `success: false` with a
/// non-null `errorDetails` rather than a raised GraphQL error.
///
/// Two invariants are inherited from the Legacy result and are upheld by the
/// [`Self::accepted`] and [`Self::rejected`] constructors:
///
/// - on success, `aggregate_version` carries the ledger's incremented version
///   and `error_details` is `None`;
/// - on failure, `aggregate_version` is `0` — the failure path computes no
///   version — and `error_details` is `Some` and non-empty.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommitOutcome {
    /// `true` iff the ledger accepted the command.
    pub success: bool,
    /// The ledger's incremented aggregate version on success, else `0`.
    pub aggregate_version: i32,
    /// `None` on success; a non-empty description of the failure otherwise.
    pub error_details: Option<String>,
}

impl CommitOutcome {
    /// Builds the accepted outcome for `aggregate_version`.
    ///
    /// The caller passes the *already incremented* version, keeping the
    /// increment rule in the implementation where the validation gate lives.
    pub fn accepted(aggregate_version: i32) -> Self {
        Self {
            success: true,
            aggregate_version,
            error_details: None,
        }
    }

    /// Builds the rejected outcome carrying `error_details`.
    ///
    /// `aggregate_version` is zeroed because a rejected command advances
    /// nothing.
    pub fn rejected(error_details: impl Into<String>) -> Self {
        Self {
            success: false,
            aggregate_version: 0,
            error_details: Some(error_details.into()),
        }
    }
}

/// The outcome of replaying an event stream into the read-side projections.
///
/// Mirrors `ledger.proto`'s `RebuildResponse` field-for-field.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RebuildOutcome {
    /// `true` when the replay ran to completion (proto field 1).
    pub complete: bool,
    /// How many events the replay reprocessed (proto field 2).
    pub total_events_reprocessed: i32,
}

/// The transactional ledger domain core, as seen by every caller.
///
/// Held in application state as `Arc<dyn LedgerCore>`, which is why the trait is
/// declared through `#[async_trait]` rather than with native `async fn`s: the
/// latter are not dyn-compatible. `Send + Sync + 'static` are the bounds that
/// make the trait object shareable across Axum's handler tasks.
///
/// Neither method returns a `Result`. That is a contract decision, not an
/// oversight — the outcome types are total over the ledger's failure modes (see
/// [`CommitOutcome`]), so a caller has no error path to forget to handle.
#[async_trait::async_trait]
pub trait LedgerCore: Send + Sync + 'static {
    /// Appends `cmd` to the event store under optimistic concurrency.
    ///
    /// Corresponds to the `CoreLedgerEngine.CommitTransaction` RPC. Reports
    /// every failure — including a rejected `expected_version` — as a
    /// [`CommitOutcome`] with `success: false` and non-empty `error_details`.
    async fn commit(&self, cmd: CommitCommand) -> CommitOutcome;

    /// Replays the event stream for one aggregate to rebuild its projections.
    ///
    /// Corresponds to the `CoreLedgerEngine.RebuildProjections` RPC. The
    /// arguments are the two fields of `RebuildRequest`, taken by reference
    /// because neither is retained.
    async fn rebuild(&self, tenant_id: &str, aggregate_id: &str) -> RebuildOutcome;
}

impl fmt::Display for CommitOutcome {
    /// Renders the outcome for logging without ever printing `raw_json_payload`.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.success, self.error_details.as_deref()) {
            (true, _) => write!(
                formatter,
                "commit accepted at version {}",
                self.aggregate_version
            ),
            (false, Some(details)) => write!(formatter, "commit rejected: {details}"),
            (false, None) => write!(formatter, "commit rejected"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal port implementation used only to exercise the trait's shape and
    /// its dyn-compatibility. The real `InProcessLedger` is a separate concern.
    #[derive(Default)]
    struct EchoLedger;

    #[async_trait::async_trait]
    impl LedgerCore for EchoLedger {
        async fn commit(&self, cmd: CommitCommand) -> CommitOutcome {
            CommitOutcome::accepted(cmd.expected_version)
        }

        async fn rebuild(&self, _tenant_id: &str, _aggregate_id: &str) -> RebuildOutcome {
            RebuildOutcome {
                complete: true,
                total_events_reprocessed: 0,
            }
        }
    }

    #[test]
    fn version_bounds_match_the_ported_legacy_constants() {
        assert_eq!(MIN_EXPECTED_VERSION, 0);
        assert_eq!(MAX_EXPECTED_VERSION, i32::MAX - 1);
        // The upper bound exists so the success path cannot overflow the
        // proto's int32 field.
        assert!(MAX_EXPECTED_VERSION.checked_add(1).is_some());
    }

    #[test]
    fn validation_execution_code_is_non_zero() {
        assert_eq!(EXECUTION_CODE_VALIDATION_ERROR, 1);
        assert_ne!(EXECUTION_CODE_VALIDATION_ERROR, 0);
    }

    #[test]
    fn commit_command_carries_every_proto_request_field() {
        let cmd = CommitCommand {
            tenant_id: "tenant-1".to_string(),
            user_id: "user-1".to_string(),
            command_type: "BookManualJournalEntry".to_string(),
            aggregate_id: "agg-1".to_string(),
            expected_version: 41,
            raw_json_payload: r#"{"amount":"10.0000"}"#.to_string(),
        };

        assert_eq!(cmd.tenant_id, "tenant-1");
        assert_eq!(cmd.user_id, "user-1");
        assert_eq!(cmd.command_type, "BookManualJournalEntry");
        assert_eq!(cmd.aggregate_id, "agg-1");
        assert_eq!(cmd.expected_version, 41);
        assert_eq!(cmd.raw_json_payload, r#"{"amount":"10.0000"}"#);
        assert_eq!(cmd.clone(), cmd);
    }

    #[test]
    fn commit_command_payload_is_carried_verbatim() {
        // The monetary pass-through contract: the port stores the client's
        // bytes and performs no numeric parse.
        let payload = r#"{"amount":"0000012.50","other":"-0.0001"}"#;
        let cmd = CommitCommand {
            raw_json_payload: payload.to_string(),
            ..CommitCommand::default()
        };

        assert_eq!(cmd.raw_json_payload, payload);
    }

    #[test]
    fn accepted_outcome_reports_the_version_with_no_error_details() {
        let outcome = CommitOutcome::accepted(42);

        assert!(outcome.success);
        assert_eq!(outcome.aggregate_version, 42);
        assert_eq!(outcome.error_details, None);
    }

    #[test]
    fn rejected_outcome_zeroes_the_version_and_carries_non_empty_details() {
        let outcome = CommitOutcome::rejected("expected_version -1 is out of range");

        assert!(!outcome.success);
        assert_eq!(
            outcome.aggregate_version, 0,
            "a rejected command advances no version"
        );
        let details = outcome.error_details.expect("failure carries details");
        assert!(!details.is_empty());
    }

    #[test]
    fn outcome_display_never_renders_the_payload() {
        assert_eq!(
            CommitOutcome::accepted(7).to_string(),
            "commit accepted at version 7"
        );
        assert_eq!(
            CommitOutcome::rejected("bad version").to_string(),
            "commit rejected: bad version"
        );
    }

    #[test]
    fn rebuild_outcome_carries_both_proto_response_fields() {
        let outcome = RebuildOutcome {
            complete: true,
            total_events_reprocessed: 0,
        };

        assert!(outcome.complete);
        assert_eq!(outcome.total_events_reprocessed, 0);
    }

    #[tokio::test]
    async fn the_port_is_usable_through_a_shared_trait_object() {
        // Application state holds the ledger as `Arc<dyn LedgerCore>`, so the
        // trait must stay dyn-compatible and shareable.
        let ledger: std::sync::Arc<dyn LedgerCore> = std::sync::Arc::new(EchoLedger);

        let outcome = ledger
            .commit(CommitCommand {
                expected_version: 5,
                ..CommitCommand::default()
            })
            .await;
        assert_eq!(outcome, CommitOutcome::accepted(5));

        let rebuilt = ledger.rebuild("tenant-1", "agg-1").await;
        assert_eq!(
            rebuilt,
            RebuildOutcome {
                complete: true,
                total_events_reprocessed: 0,
            }
        );
    }

    #[tokio::test]
    async fn the_port_object_crosses_a_task_boundary() {
        // `Send + Sync + 'static` is what lets a handler task hold the ledger.
        let ledger: std::sync::Arc<dyn LedgerCore> = std::sync::Arc::new(EchoLedger);
        let moved = std::sync::Arc::clone(&ledger);

        let outcome = tokio::spawn(async move {
            moved
                .commit(CommitCommand {
                    expected_version: MIN_EXPECTED_VERSION,
                    ..CommitCommand::default()
                })
                .await
        })
        .await
        .expect("the spawned task completes");

        assert!(outcome.success);
    }
}
