//! The retained tonic wire surface, compiled only under the `grpc` feature.
//!
//! # Why this module exists at all
//!
//! Absorbing `apps/ledger` into the unified backend removes a *transport*, not
//! a contract. `ledger.proto` is a frozen artefact, and discarding the code that
//! speaks it would mean redesigning the wire surface from scratch if it ever has
//! to be re-exposed — to a second consumer, or to a language that cannot link
//! against a Rust crate. So the tonic server is kept, verbatim in behaviour,
//! behind a feature that is **off in the default set** (Requirements 1.8, 1.9).
//!
//! The consequence worth stating plainly: on the default build this file does
//! not exist as far as the compiler is concerned. `tonic`, `prost`, and the
//! protobuf compiler are optional dependencies, so `cargo check --workspace`
//! compiles none of them and the process binds no listener — there is no
//! entry point to bind one with.
//!
//! # This is an adapter, not a second implementation
//!
//! [`LedgerGrpcService`] holds an `Arc<dyn LedgerCore>` and does nothing but
//! translate. The domain logic lives in [`InProcessLedger`](crate::InProcessLedger)
//! and is reached through the same port every other caller uses, so enabling the
//! feature cannot produce behaviour that differs from the in-process path. A
//! self-contained tonic service — the shape the Legacy `apps/ledger` had, with
//! the validation gate inlined in `commit_transaction` — would have been exactly
//! the duplication that lets the two paths drift.
//!
//! # Re-widening the collapsed response
//!
//! The Legacy Python client folded `CommitTransactionResponse`'s four fields
//! onto three (see the [`crate::port`] module documentation), and
//! [`CommitOutcome`](crate::CommitOutcome) mirrors that collapsed shape.
//! Mapping back onto the wire type therefore has to *re-derive* what the
//! collapse discarded:
//!
//! | Wire field | Recovered from |
//! |---|---|
//! | `is_success` | `CommitOutcome::success` |
//! | `execution_code` | `0` on success, else [`EXECUTION_CODE_VALIDATION_ERROR`] |
//! | `dynamic_version` | `CommitOutcome::aggregate_version` (already `0` on failure) |
//! | `tracking_error` | `CommitOutcome::error_details`, `None` rendering as `""` |
//!
//! `execution_code` is the only field the port does not carry, which is why
//! [`EXECUTION_CODE_VALIDATION_ERROR`] is declared in `port.rs` rather than
//! here: the constant is part of the ported contract, and the value must stay
//! pinned whether or not this module is compiled. Reconstructing it is sound
//! because the stub has exactly one failure mode — the optimistic-concurrency
//! validation gate — so a `success: false` outcome can only mean that code.
//!
//! # A gRPC deadline would be meaningful here again
//!
//! The port drops the Legacy 5-second channel-readiness wait and RPC deadline
//! because an in-process call has no channel to wait on (Requirement 1.17).
//! A deployment that enables this feature reintroduces a network hop and, with
//! it, the case for a deadline — but that belongs to the *client* of this
//! service, not to the service itself, so nothing is reinstated here.

use std::net::SocketAddr;
use std::sync::Arc;

use tonic::transport::Server;
use tonic::{Request, Response, Status};

use crate::port::{CommitCommand, EXECUTION_CODE_VALIDATION_ERROR, LedgerCore};

/// Prost message types and tonic service stubs generated from
/// `proto/ledger.proto`.
///
/// The lint allowances cover generated code only. The `default_build_surface`
/// integration test pins the proto's bytes, so what lands here is determined by
/// the frozen contract rather than by anything editable in this crate.
#[allow(clippy::all, clippy::pedantic, missing_docs)]
pub mod proto {
    tonic::include_proto!("ledger");
}

use proto::core_ledger_engine_server::{CoreLedgerEngine, CoreLedgerEngineServer};
use proto::{CommitTransactionRequest, CommitTransactionResponse, RebuildRequest, RebuildResponse};

/// The `CoreLedgerEngine` tonic service, adapting the wire contract onto
/// [`LedgerCore`].
///
/// Cloneable and cheap to clone: the ledger is shared through an `Arc`, exactly
/// as it is in the unified backend's application state.
#[derive(Clone)]
pub struct LedgerGrpcService {
    core: Arc<dyn LedgerCore>,
}

impl LedgerGrpcService {
    /// Wraps `core` in the wire adapter.
    ///
    /// The argument is the trait object rather than a concrete type so that a
    /// later event-store implementation is exposed over gRPC without touching
    /// this module.
    #[must_use]
    pub fn new(core: Arc<dyn LedgerCore>) -> Self {
        Self { core }
    }
}

impl std::fmt::Debug for LedgerGrpcService {
    /// `dyn LedgerCore` is not `Debug`, so the wrapper renders its own name
    /// only. Nothing about a request is ever formatted here.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("LedgerGrpcService").finish()
    }
}

#[tonic::async_trait]
impl CoreLedgerEngine for LedgerGrpcService {
    /// Delegates to [`LedgerCore::commit`] and re-widens the outcome onto
    /// `CommitTransactionResponse`.
    ///
    /// Returns `Ok` for a rejected commit, not a `Status`. That is the Legacy
    /// behaviour and it is load-bearing: the validation rejection is a
    /// *domain outcome* carried in the response body, and turning it into a
    /// gRPC error would change what every existing client sees.
    async fn commit_transaction(
        &self,
        request: Request<CommitTransactionRequest>,
    ) -> Result<Response<CommitTransactionResponse>, Status> {
        let req = request.into_inner();

        let outcome = self
            .core
            .commit(CommitCommand {
                tenant_id: req.tenant_id,
                user_id: req.user_id,
                command_type: req.command_type,
                aggregate_id: req.aggregate_id,
                expected_version: req.expected_version,
                raw_json_payload: req.raw_json_payload,
            })
            .await;

        Ok(Response::new(CommitTransactionResponse {
            is_success: outcome.success,
            // The stub's sole failure mode is the validation gate, so a
            // rejection can carry no other code.
            execution_code: if outcome.success {
                0
            } else {
                EXECUTION_CODE_VALIDATION_ERROR
            },
            // Already zero on the failure path — the port zeroes it there — so
            // this is a straight carry rather than a second zeroing rule.
            dynamic_version: outcome.aggregate_version,
            tracking_error: outcome.error_details.unwrap_or_default(),
        }))
    }

    /// Delegates to [`LedgerCore::rebuild`] and maps the outcome field-for-field.
    async fn rebuild_projections(
        &self,
        request: Request<RebuildRequest>,
    ) -> Result<Response<RebuildResponse>, Status> {
        let req = request.into_inner();

        let outcome = self.core.rebuild(&req.tenant_id, &req.aggregate_id).await;

        Ok(Response::new(RebuildResponse {
            complete: outcome.complete,
            total_events_reprocessed: outcome.total_events_reprocessed,
        }))
    }
}

/// The address the Legacy service bound, and the only one [`serve`] defaults to.
///
/// Built from [`crate::LEDGER_GRPC_PORT`], which is declared unconditionally so
/// the default build can assert that nothing is listening on it.
#[must_use]
pub fn default_addr() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], crate::LEDGER_GRPC_PORT))
}

/// Builds the tonic service for `core`, ready to be added to a `Server`.
///
/// Exposed separately from [`serve`] so a caller that already owns a `Server`
/// builder — one also serving reflection or health, say — can compose rather
/// than being forced through this crate's own binding.
#[must_use]
pub fn service(core: Arc<dyn LedgerCore>) -> CoreLedgerEngineServer<LedgerGrpcService> {
    CoreLedgerEngineServer::new(LedgerGrpcService::new(core))
}

/// Binds `addr` and serves `CoreLedgerEngine` until the future is dropped.
///
/// **This is the crate's only listener-binding entry point, and it does not
/// exist on the default build.** That is what makes "no gRPC listener on the
/// default build" a structural guarantee rather than a runtime convention: the
/// absence is enforced by `#[cfg]`, and no amount of misconfiguration can
/// summon a listener that was never compiled.
///
/// A bind failure — the port already being in use, most likely — surfaces as the
/// returned error rather than a panic, leaving the decision to the caller.
///
/// # Errors
///
/// Returns [`tonic::transport::Error`] if the address cannot be bound or the
/// server terminates abnormally.
pub async fn serve(
    addr: SocketAddr,
    core: Arc<dyn LedgerCore>,
) -> Result<(), tonic::transport::Error> {
    Server::builder()
        .add_service(service(core))
        .serve(addr)
        .await
}

#[cfg(test)]
mod tests {
    use std::net::TcpStream;
    use std::time::Duration;

    use super::*;
    use crate::port::{MAX_EXPECTED_VERSION, MIN_EXPECTED_VERSION};
    use crate::{InProcessLedger, LEDGER_GRPC_PORT};

    /// The adapter under test, over the real default ledger. Nothing is mocked:
    /// the point of these assertions is that the wire surface and the in-process
    /// path agree, which a stubbed core would hide.
    fn service_over_the_default_ledger() -> LedgerGrpcService {
        LedgerGrpcService::new(Arc::new(InProcessLedger::new()))
    }

    fn commit_request(expected_version: i32) -> Request<CommitTransactionRequest> {
        Request::new(CommitTransactionRequest {
            expected_version,
            ..CommitTransactionRequest::default()
        })
    }

    /// Reserves a port by binding it, reading the assignment, then releasing it.
    ///
    /// The tests must not touch [`LEDGER_GRPC_PORT`]: the default-build
    /// assertion is that nothing is listening there, and a test that bound it
    /// would be racing its own suite.
    fn free_port() -> u16 {
        let listener =
            std::net::TcpListener::bind(("127.0.0.1", 0)).expect("an ephemeral port must bind");
        listener
            .local_addr()
            .expect("a bound listener has a local address")
            .port()
    }

    /// Whether a TCP connection to `127.0.0.1:port` can be established.
    ///
    /// The same instrument the default-build test uses, exercised here against a
    /// listener that genuinely exists.
    fn something_is_listening_on(port: u16) -> bool {
        TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_millis(250),
        )
        .is_ok()
    }

    #[tokio::test]
    async fn commit_transaction_reports_the_incremented_version_on_a_valid_request() {
        let svc = service_over_the_default_ledger();

        let resp = svc
            .commit_transaction(Request::new(CommitTransactionRequest {
                tenant_id: "tenant-1".to_string(),
                user_id: "user-1".to_string(),
                command_type: "BookManualJournalEntry".to_string(),
                aggregate_id: "agg-1".to_string(),
                expected_version: 41,
                raw_json_payload: "{}".to_string(),
            }))
            .await
            .expect("a valid commit is not a transport error")
            .into_inner();

        assert!(resp.is_success);
        assert_eq!(resp.execution_code, 0);
        assert_eq!(resp.dynamic_version, 42);
        assert_eq!(resp.tracking_error, "");
    }

    #[tokio::test]
    async fn commit_transaction_carries_the_ported_version_boundaries() {
        let svc = service_over_the_default_ledger();

        for (expected_version, dynamic_version) in
            [(MIN_EXPECTED_VERSION, 1), (MAX_EXPECTED_VERSION, i32::MAX)]
        {
            let resp = svc
                .commit_transaction(commit_request(expected_version))
                .await
                .expect("a valid commit is not a transport error")
                .into_inner();

            assert!(resp.is_success, "{expected_version} must be accepted");
            assert_eq!(resp.dynamic_version, dynamic_version);
        }
    }

    #[tokio::test]
    async fn a_rejected_commit_reports_the_validation_execution_code_over_the_wire() {
        // This is the field the port does not carry, reconstructed here. If the
        // reconstruction were dropped, a client could no longer distinguish a
        // rejection by code.
        let svc = service_over_the_default_ledger();

        for expected_version in [-1, i32::MIN, i32::MAX] {
            let resp = svc
                .commit_transaction(commit_request(expected_version))
                .await
                .expect("a rejection is a response body, not a Status")
                .into_inner();

            assert!(!resp.is_success, "{expected_version} must be rejected");
            assert_eq!(
                resp.execution_code, EXECUTION_CODE_VALIDATION_ERROR,
                "a rejection must report the validation code, not zero"
            );
            assert_eq!(
                resp.dynamic_version, 0,
                "the failure path advances no version"
            );
            assert!(!resp.tracking_error.is_empty());
        }
    }

    #[tokio::test]
    async fn the_wire_error_text_is_the_same_string_the_port_returns() {
        // `tracking_error` and `CommitOutcome::error_details` must not diverge:
        // gate P12 diffs this text against the Legacy corpus.
        let svc = service_over_the_default_ledger();
        let ledger: Arc<dyn LedgerCore> = Arc::new(InProcessLedger::new());

        let resp = svc
            .commit_transaction(commit_request(-1))
            .await
            .expect("a rejection is a response body, not a Status")
            .into_inner();
        let outcome = ledger
            .commit(CommitCommand {
                expected_version: -1,
                ..CommitCommand::default()
            })
            .await;

        assert_eq!(Some(resp.tracking_error), outcome.error_details);
    }

    #[tokio::test]
    async fn rebuild_projections_reports_completion() {
        let svc = service_over_the_default_ledger();

        let resp = svc
            .rebuild_projections(Request::new(RebuildRequest {
                tenant_id: "tenant-1".to_string(),
                aggregate_id: "agg-1".to_string(),
            }))
            .await
            .expect("rebuild is not a transport error")
            .into_inner();

        assert!(resp.complete);
        assert_eq!(resp.total_events_reprocessed, 0);
    }

    #[tokio::test]
    async fn the_feature_build_binds_a_listener_and_answers_a_real_client() {
        // The positive control for the default build's no-listener assertion:
        // the same probe, on the same instrument, against a server that is
        // genuinely running. It proves the probe reports `true` when something
        // is listening, so the default build's `false` is an observation rather
        // than a foregone conclusion.
        let port = free_port();
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        assert!(
            !something_is_listening_on(port),
            "the reserved port must start out unbound"
        );

        let server = tokio::spawn(serve(addr, Arc::new(InProcessLedger::new())));

        let mut client = None;
        for _ in 0..50 {
            match proto::core_ledger_engine_client::CoreLedgerEngineClient::connect(format!(
                "http://{addr}"
            ))
            .await
            {
                Ok(connected) => {
                    client = Some(connected);
                    break;
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
        let mut client = client.expect("the served endpoint must accept a client");

        assert!(
            something_is_listening_on(port),
            "the probe must detect the listener the grpc feature bound"
        );

        let resp = client
            .commit_transaction(CommitTransactionRequest {
                expected_version: 41,
                ..CommitTransactionRequest::default()
            })
            .await
            .expect("the round trip must succeed")
            .into_inner();

        assert!(resp.is_success);
        assert_eq!(resp.dynamic_version, 42);

        let rebuilt = client
            .rebuild_projections(RebuildRequest::default())
            .await
            .expect("the round trip must succeed")
            .into_inner();

        assert!(rebuilt.complete);
        assert_eq!(rebuilt.total_events_reprocessed, 0);

        server.abort();
    }

    #[test]
    fn the_default_address_is_the_legacy_ledger_port() {
        assert_eq!(default_addr().port(), LEDGER_GRPC_PORT);
        assert!(
            default_addr().ip().is_unspecified(),
            "the Legacy service bound 0.0.0.0"
        );
    }
}
