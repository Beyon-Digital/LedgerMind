"""gRPC client bridging the inbound adapter to the Rust ``Ledger_Core``.

This module is the outbound side of the CQRS command path (design Flow 1). It
forwards ``bookManualJournalEntry`` mutations to the ``CoreLedgerEngine``
service as ``CommitTransaction`` RPCs over the internal ``:50051`` port and maps
the protobuf response back to the GraphQL ``TransactionStatus`` shape.

Resilience is the contract here (Requirement 9). Every failure mode of the
channel — the core being unreachable within the connection timeout, the RPC
exceeding its deadline, or any other channel-level gRPC error — is caught and
converted into a :class:`LedgerCommitResult` with ``success = False`` and a
non-empty ``error_details`` string. The forwarding call never propagates a
``grpc.RpcError`` (or any other exception) to its caller, so a transient ledger
outage degrades to a recoverable error rather than crashing the adapter
process (Requirement 9.3).
"""

from __future__ import annotations

import os
from dataclasses import dataclass

import grpc

from .ledger_grpc import ledger_pb2, ledger_pb2_grpc

__all__ = [
    "LedgerCommitResult",
    "commit_transaction",
    "LEDGER_GRPC_ADDR_ENV",
    "DEFAULT_LEDGER_GRPC_ADDR",
    "CONNECT_TIMEOUT_SECONDS",
    "RPC_DEADLINE_SECONDS",
]

#: Environment variable holding the ledger core's ``host:port`` gRPC address.
LEDGER_GRPC_ADDR_ENV = "LEDGER_GRPC_ADDR"

#: Default address the ledger core binds to locally (see ``apps/ledger``).
DEFAULT_LEDGER_GRPC_ADDR = "localhost:50051"

#: Maximum time to wait for the gRPC channel to become ready (Requirement 9.1).
CONNECT_TIMEOUT_SECONDS = 5.0

#: Maximum time to wait for the ``CommitTransaction`` RPC (Requirement 9.2).
RPC_DEADLINE_SECONDS = 5.0


@dataclass(frozen=True)
class LedgerCommitResult:
    """The adapter-side outcome of forwarding a ``CommitTransaction`` RPC.

    This is the toolchain-neutral result the GraphQL layer maps onto
    ``TransactionStatus``. On success it carries the ledger's incremented
    aggregate version; on any failure it carries a non-empty human-readable
    ``error_details`` and ``aggregate_version = 0``.

    Attributes:
        success: ``True`` iff the ledger core accepted the command.
        aggregate_version: The ledger's ``dynamic_version`` on success, else 0.
        error_details: ``None`` on success; a non-empty description of the
            failure (unreachable core, deadline exceeded, validation error, or
            channel failure) otherwise.
    """

    success: bool
    aggregate_version: int
    error_details: str | None = None


def _ledger_address() -> str:
    """Return the configured ledger gRPC address, falling back to the default.

    An unset or empty :data:`LEDGER_GRPC_ADDR_ENV` resolves to
    :data:`DEFAULT_LEDGER_GRPC_ADDR` so local development needs no configuration.
    """
    return os.environ.get(LEDGER_GRPC_ADDR_ENV) or DEFAULT_LEDGER_GRPC_ADDR


def commit_transaction(
    *,
    tenant_id: str,
    user_id: str,
    command_type: str,
    aggregate_id: str,
    expected_version: int,
    raw_json_payload: str,
    address: str | None = None,
) -> LedgerCommitResult:
    """Forward a ``CommitTransaction`` command to the ledger core.

    Opens an insecure channel to the ledger core, waits up to
    :data:`CONNECT_TIMEOUT_SECONDS` for it to become ready, then issues the RPC
    with a :data:`RPC_DEADLINE_SECONDS` deadline. The channel is always closed
    before returning.

    Args:
        tenant_id: The active tenant the command is scoped to.
        user_id: The acting user (token subject).
        command_type: The domain command name (e.g. ``"BookManualJournalEntry"``).
        aggregate_id: The target aggregate's identifier.
        expected_version: The optimistic-concurrency version the caller expects.
        raw_json_payload: The opaque, string-encoded command payload.
        address: Optional explicit ``host:port`` override; defaults to the
            configured :data:`LEDGER_GRPC_ADDR_ENV` / :data:`DEFAULT_LEDGER_GRPC_ADDR`.

    Returns:
        A :class:`LedgerCommitResult`. ``success = True`` with the incremented
        ``aggregate_version`` when the core accepts the command; otherwise
        ``success = False`` with a non-empty ``error_details``.

    Note:
        This function never raises ``grpc.RpcError`` (or other channel errors).
        All failures are reported via the returned result (Requirement 9.3).
    """
    target = address or _ledger_address()
    channel = grpc.insecure_channel(target)
    try:
        # Enforce the connection-attempt timeout explicitly: wait for the
        # channel to reach READY rather than letting the first RPC block on a
        # half-open connection (Requirement 9.1).
        try:
            grpc.channel_ready_future(channel).result(timeout=CONNECT_TIMEOUT_SECONDS)
        except grpc.FutureTimeoutError:
            return LedgerCommitResult(
                success=False,
                aggregate_version=0,
                error_details=(
                    f"Ledger core unreachable at {target}: connection attempt "
                    f"timed out after {CONNECT_TIMEOUT_SECONDS:g}s"
                ),
            )

        stub = ledger_pb2_grpc.CoreLedgerEngineStub(channel)
        request = ledger_pb2.CommitTransactionRequest(
            tenant_id=tenant_id,
            user_id=user_id,
            command_type=command_type,
            aggregate_id=aggregate_id,
            expected_version=expected_version,
            raw_json_payload=raw_json_payload,
        )

        try:
            response = stub.CommitTransaction(request, timeout=RPC_DEADLINE_SECONDS)
        except grpc.RpcError as exc:
            return _result_from_rpc_error(exc, target)

        if not response.is_success:
            detail = response.tracking_error or (
                f"Ledger core rejected the command "
                f"(execution_code={response.execution_code})"
            )
            return LedgerCommitResult(
                success=False, aggregate_version=0, error_details=detail
            )

        return LedgerCommitResult(
            success=True,
            aggregate_version=response.dynamic_version,
            error_details=None,
        )
    except Exception as exc:  # noqa: BLE001 - never let the caller crash.
        # Any unexpected channel-level failure is still degraded to a
        # recoverable error so the adapter stays available (Requirement 9.3).
        return LedgerCommitResult(
            success=False,
            aggregate_version=0,
            error_details=f"Ledger channel failure: {exc}",
        )
    finally:
        channel.close()


def _result_from_rpc_error(exc: grpc.RpcError, target: str) -> LedgerCommitResult:
    """Map a ``grpc.RpcError`` onto a failed :class:`LedgerCommitResult`.

    Distinguishes the deadline-exceeded and unavailable cases so the surfaced
    ``error_details`` is actionable, while still degrading every other gRPC
    status to a non-empty error string.
    """
    code = exc.code() if callable(getattr(exc, "code", None)) else None
    detail = exc.details() if callable(getattr(exc, "details", None)) else None

    if code is grpc.StatusCode.DEADLINE_EXCEEDED:
        message = (
            f"Ledger core request exceeded its {RPC_DEADLINE_SECONDS:g}s deadline"
        )
    elif code is grpc.StatusCode.UNAVAILABLE:
        message = f"Ledger core unreachable at {target}"
    else:
        code_name = code.name if code is not None else "UNKNOWN"
        message = f"Ledger channel failure ({code_name})"

    if detail:
        message = f"{message}: {detail}"

    return LedgerCommitResult(success=False, aggregate_version=0, error_details=message)
