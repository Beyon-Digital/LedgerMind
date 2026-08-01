//! In-process ledger core for the unified FinOps backend.
//!
//! The crate absorbs the Legacy `apps/ledger` gRPC service. Its public surface
//! is the [`LedgerCore`] port: callers hold `Arc<dyn LedgerCore>` and traverse
//! no network transport on the default build. The tonic wire surface is
//! retained behind the non-default `grpc` feature so the contract can be
//! re-exposed without redesign.
//!
//! [`InProcessLedger`] is the default implementation behind that port. It
//! carries the Legacy stub's behaviour verbatim — absorbing the service is a
//! transport change, not a domain change — so it validates the
//! optimistic-concurrency version and computes the next one without touching an
//! event store.

pub mod in_process;
pub mod port;

pub use in_process::InProcessLedger;
pub use port::{
    CommitCommand, CommitOutcome, EXECUTION_CODE_VALIDATION_ERROR, LedgerCore,
    MAX_EXPECTED_VERSION, MIN_EXPECTED_VERSION, RebuildOutcome,
};
