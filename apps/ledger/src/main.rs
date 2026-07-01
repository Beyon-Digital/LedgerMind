// Generated protobuf types and gRPC service stubs for the `ledger` package.
// Produced by tonic-build (see build.rs) from proto/ledger.proto.
pub mod ledger {
    tonic::include_proto!("ledger");
}

use tonic::{transport::Server, Request, Response, Status};

use ledger::core_ledger_engine_server::{CoreLedgerEngine, CoreLedgerEngineServer};
use ledger::{
    CommitTransactionRequest, CommitTransactionResponse, RebuildRequest, RebuildResponse,
};

/// Inclusive lower bound for a valid `expected_version`.
const MIN_EXPECTED_VERSION: i32 = 0;
/// Inclusive upper bound for a valid `expected_version`.
///
/// The PRD defines the optimistic-concurrency version range as
/// `0..=9_223_372_036_854_775_806` (i64::MAX - 1). The `ledger.proto`
/// contract types `expected_version` as `int32`, so we honor the same
/// "max value minus one" semantics within the wire type's range:
/// the largest accepted value is `i32::MAX - 1`, which guarantees
/// `expected_version + 1` never overflows `i32`.
const MAX_EXPECTED_VERSION: i32 = i32::MAX - 1;

/// Non-zero execution code returned when a request fails validation.
const EXECUTION_CODE_VALIDATION_ERROR: i32 = 1;

// Property-based test for Property 3 (version monotonicity). Kept in its own
// file to avoid collisions with the other ledger test modules.
#[cfg(test)]
#[path = "version_monotonicity_prop.rs"]
mod version_monotonicity_prop;

// Property-based test for Property 4 (determinism). Kept in its own file to
// avoid collisions with the other ledger test modules.
#[cfg(test)]
#[path = "determinism_prop.rs"]
mod determinism_prop;

/// The transactional domain core. In the scaffold this is a deterministic,
/// side-effect-free stub: it validates the optimistic-concurrency version
/// and computes the next version without touching any event store.
#[derive(Default)]
struct LedgerService;

#[tonic::async_trait]
impl CoreLedgerEngine for LedgerService {
    async fn commit_transaction(
        &self,
        request: Request<CommitTransactionRequest>,
    ) -> Result<Response<CommitTransactionResponse>, Status> {
        let req = request.into_inner();

        // Validation gate: reject out-of-range versions. A value below 0 or
        // at i32::MAX (which would overflow on +1) is invalid. No ledger
        // state is mutated on the failure path.
        if req.expected_version < MIN_EXPECTED_VERSION
            || req.expected_version > MAX_EXPECTED_VERSION
        {
            return Ok(Response::new(CommitTransactionResponse {
                is_success: false,
                execution_code: EXECUTION_CODE_VALIDATION_ERROR,
                dynamic_version: 0,
                tracking_error: format!(
                    "expected_version {} is outside the valid range {}..={}",
                    req.expected_version, MIN_EXPECTED_VERSION, MAX_EXPECTED_VERSION
                ),
            }));
        }

        // Success path: optimistic-concurrency placeholder — the next version
        // is exactly one past the expected version.
        Ok(Response::new(CommitTransactionResponse {
            is_success: true,
            execution_code: 0,
            dynamic_version: req.expected_version + 1,
            tracking_error: String::new(),
        }))
    }

    async fn rebuild_projections(
        &self,
        _request: Request<RebuildRequest>,
    ) -> Result<Response<RebuildResponse>, Status> {
        // Scaffold: no event stream to replay yet, so report immediate
        // completion with zero events reprocessed.
        Ok(Response::new(RebuildResponse {
            complete: true,
            total_events_reprocessed: 0,
        }))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Bind the gRPC server to the internal ledger port. The FastAPI inbound
    // adapter is the sole client over this channel.
    let addr = "0.0.0.0:50051".parse()?;
    let service = LedgerService::default();

    println!("Core Ledger Engine gRPC server listening on {addr}");

    // `serve` binds the TCP listener; a bind failure (e.g. port in use)
    // surfaces here as an error, which propagates out of `main` and causes
    // a non-zero process exit.
    Server::builder()
        .add_service(CoreLedgerEngineServer::new(service))
        .serve(addr)
        .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn commit_transaction_increments_version_on_valid_request() {
        let svc = LedgerService::default();
        let req = Request::new(CommitTransactionRequest {
            tenant_id: "tenant-1".to_string(),
            user_id: "user-1".to_string(),
            command_type: "BookManualJournalEntry".to_string(),
            aggregate_id: "agg-1".to_string(),
            expected_version: 41,
            raw_json_payload: "{}".to_string(),
        });

        let resp = svc.commit_transaction(req).await.unwrap().into_inner();

        assert!(resp.is_success);
        assert_eq!(resp.execution_code, 0);
        assert_eq!(resp.dynamic_version, 42);
        assert_eq!(resp.tracking_error, "");
    }

    #[tokio::test]
    async fn commit_transaction_accepts_lower_boundary_zero() {
        let svc = LedgerService::default();
        let req = Request::new(CommitTransactionRequest {
            expected_version: MIN_EXPECTED_VERSION,
            ..Default::default()
        });

        let resp = svc.commit_transaction(req).await.unwrap().into_inner();

        assert!(resp.is_success);
        assert_eq!(resp.dynamic_version, 1);
    }

    #[tokio::test]
    async fn commit_transaction_accepts_upper_boundary() {
        let svc = LedgerService::default();
        let req = Request::new(CommitTransactionRequest {
            expected_version: MAX_EXPECTED_VERSION,
            ..Default::default()
        });

        let resp = svc.commit_transaction(req).await.unwrap().into_inner();

        assert!(resp.is_success);
        assert_eq!(resp.dynamic_version, i32::MAX);
    }

    #[tokio::test]
    async fn commit_transaction_rejects_negative_version() {
        let svc = LedgerService::default();
        let req = Request::new(CommitTransactionRequest {
            expected_version: -1,
            ..Default::default()
        });

        let resp = svc.commit_transaction(req).await.unwrap().into_inner();

        assert!(!resp.is_success);
        assert_ne!(resp.execution_code, 0);
        assert!(!resp.tracking_error.is_empty());
    }

    #[tokio::test]
    async fn commit_transaction_rejects_overflowing_max_version() {
        let svc = LedgerService::default();
        let req = Request::new(CommitTransactionRequest {
            expected_version: i32::MAX,
            ..Default::default()
        });

        let resp = svc.commit_transaction(req).await.unwrap().into_inner();

        assert!(!resp.is_success);
        assert_ne!(resp.execution_code, 0);
        assert!(!resp.tracking_error.is_empty());
    }

    #[tokio::test]
    async fn commit_transaction_rejects_extreme_negative_version() {
        // The far end of the invalid negative range (one past the wire type's
        // lower limit) must be rejected just like a single step out of range.
        let svc = LedgerService::default();
        let req = Request::new(CommitTransactionRequest {
            expected_version: i32::MIN,
            ..Default::default()
        });

        let resp = svc.commit_transaction(req).await.unwrap().into_inner();

        assert!(!resp.is_success);
        assert_ne!(resp.execution_code, 0);
        assert!(!resp.tracking_error.is_empty());
    }

    #[tokio::test]
    async fn commit_transaction_failure_leaves_version_unmutated() {
        // Req 8.6: the validation-failure path must not mutate ledger state.
        // The response must surface no computed next version (dynamic_version
        // stays at its zero default) and the error must name the bad input.
        let svc = LedgerService::default();
        let req = Request::new(CommitTransactionRequest {
            expected_version: -1,
            ..Default::default()
        });

        let resp = svc.commit_transaction(req).await.unwrap().into_inner();

        assert!(!resp.is_success);
        assert_eq!(
            resp.dynamic_version, 0,
            "failure path must not compute or advance a version"
        );
        assert!(resp.tracking_error.contains("expected_version"));
    }

    #[tokio::test]
    async fn rebuild_projections_reports_completion() {
        let svc = LedgerService::default();
        let req = Request::new(RebuildRequest {
            tenant_id: "tenant-1".to_string(),
            aggregate_id: "agg-1".to_string(),
        });

        let resp = svc.rebuild_projections(req).await.unwrap().into_inner();

        assert!(resp.complete);
        assert_eq!(resp.total_events_reprocessed, 0);
    }

    #[tokio::test]
    async fn rebuild_projections_reports_completion_for_empty_request() {
        // Req 8.8: completion is reported regardless of request contents; the
        // scaffold has no event stream to replay.
        let svc = LedgerService::default();
        let req = Request::new(RebuildRequest::default());

        let resp = svc.rebuild_projections(req).await.unwrap().into_inner();

        assert!(resp.complete);
        assert_eq!(resp.total_events_reprocessed, 0);
    }
}
