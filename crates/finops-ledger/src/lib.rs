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
//!
//! `proto/ledger.proto` is carried in this crate byte-for-byte as the Legacy
//! service had it. It is a frozen contract, so it is *not* compiled, linted, or
//! rewritten on the default build — only the `grpc` feature's build script reads
//! it — and `tests/default_build_surface.rs` pins its bytes against a digest so
//! an incidental edit cannot pass unnoticed.

#[cfg(feature = "grpc")]
pub mod grpc;
pub mod in_process;
pub mod port;

/// The TCP port the Legacy `apps/ledger` service bound, and the only port the
/// `grpc` feature's `grpc::serve` defaults to.
///
/// Declared **unconditionally** — including on the default build, where nothing
/// binds it — for one reason: it lets the default build *assert* that nothing is
/// listening there (Requirement 1.8). A constant that vanished with the feature
/// would leave the absence untestable.
pub const LEDGER_GRPC_PORT: u16 = 50_051;

pub use in_process::InProcessLedger;
pub use port::{
    CommitCommand, CommitOutcome, EXECUTION_CODE_VALIDATION_ERROR, LedgerCore,
    MAX_EXPECTED_VERSION, MIN_EXPECTED_VERSION, RebuildOutcome,
};
