"""EXAMPLE tests for the command resolvers' failure paths and override perimeter.

These are fast, network-free EXAMPLE (non-property) tests covering the concrete
failure and success cases of :mod:`finops_api.graphql.resolvers_command`:

* The gRPC deadline path surfaces ``success=False`` with non-null
  ``error_details`` (Requirement 4.4).
* A gRPC transport failure degrades to a graceful ``success=False`` result
  rather than an unhandled exception (Requirement 4.5).
* ``overrideAiReconciliation`` returns ``{success: True, reconciled_at}`` on a
  successful recording/forwarding (Requirement 5.3), performs
  validation/recording only — forwarding a ``RECONCILIATION_OVERRIDE`` command
  with no AI matching (Requirements 5.1, 5.5), and returns ``success=False``
  when recording/forwarding fails, whether the downstream reports it or raises
  (Requirement 5.4).

The reused :func:`finops_api.ledger_client.commit_transaction` already converts
a deadline/transport failure into a non-raising failure result, so these tests
patch ``finops_api.graphql.resolvers_command.commit_transaction`` to RETURN the
relevant :class:`LedgerCommitResult` and assert the resolver surfaces it.

_Validates: Requirements 4.4, 4.5, 5.1, 5.3, 5.4, 5.5_
"""

from __future__ import annotations

import uuid
from unittest.mock import patch

import pytest

from finops_api.auth import TenantContext
from finops_api.graphql_schema import (
    JournalEntryInput,
    JournalLineInput,
    ReconciliationOverrideInput,
)
from finops_api.ledger_client import LedgerCommitResult
from finops_api.graphql.resolvers_command import (
    RECONCILIATION_OVERRIDE_COMMAND,
    resolve_book_manual_journal_entry,
    resolve_override_ai_reconciliation,
)

_PATCH_TARGET = "finops_api.graphql.resolvers_command.commit_transaction"


def _ctx() -> TenantContext:
    """An already-authorized tenant context (guards run before the resolver)."""
    return TenantContext(
        user_id="user-1",
        tenant_id="tenant-1",
        schema_name="tenant_1",
        scopes=["ledger:write", "invoice:approve"],
    )


def _journal_entry() -> JournalEntryInput:
    """A minimal balanced manual journal entry with string-encoded amounts."""
    return JournalEntryInput(
        description="Manual posting",
        value_date="2026-01-15",
        lines=[
            JournalLineInput(
                account_number="1000-Cash",
                debit_amount="100.0000",
                credit_amount="0.0000",
            ),
            JournalLineInput(
                account_number="4000-Revenue",
                debit_amount="0.0000",
                credit_amount="100.0000",
            ),
        ],
    )


def _override_input() -> ReconciliationOverrideInput:
    """A reconciliation override pairing a bank txn with a system entity."""
    return ReconciliationOverrideInput(
        bank_transaction_id=uuid.uuid4(),
        matched_system_entity_id=uuid.uuid4(),
        override_reason="Operator confirmed match",
    )


# --------------------------------------------------------------------------- #
# Requirement 4.4 — the gRPC deadline path yields success=False + errorDetails
# --------------------------------------------------------------------------- #
def test_book_journal_entry_deadline_yields_failure_with_error_details() -> None:
    """A deadline-exceeded result surfaces as success=False with details (Req 4.4)."""
    deadline_result = LedgerCommitResult(
        success=False,
        aggregate_version=0,
        error_details="Ledger core request exceeded its 5s deadline",
    )

    with patch(_PATCH_TARGET, return_value=deadline_result) as mock_commit:
        status = resolve_book_manual_journal_entry(_ctx(), _journal_entry())

    assert status.success is False
    assert status.error_details is not None
    assert status.error_details != ""
    assert "deadline" in status.error_details
    assert status.aggregate_version == 0
    mock_commit.assert_called_once()


# --------------------------------------------------------------------------- #
# Requirement 4.5 — a transport failure degrades gracefully (no exception)
# --------------------------------------------------------------------------- #
def test_book_journal_entry_transport_failure_is_graceful() -> None:
    """An unreachable-core result yields a graceful success=False (Req 4.5)."""
    transport_result = LedgerCommitResult(
        success=False,
        aggregate_version=0,
        error_details="Ledger core unreachable at localhost:50051",
    )

    with patch(_PATCH_TARGET, return_value=transport_result):
        # Must not raise — the resolver surfaces the failure result.
        status = resolve_book_manual_journal_entry(_ctx(), _journal_entry())

    assert status.success is False
    assert status.error_details
    assert "unreachable" in status.error_details


# --------------------------------------------------------------------------- #
# Requirement 5.3 — override returns {success: True, reconciled_at} on success
# --------------------------------------------------------------------------- #
async def test_override_success_returns_reconciled_at() -> None:
    """A successful recording returns success=True with a timestamp (Req 5.3)."""
    success_result = LedgerCommitResult(
        success=True, aggregate_version=1, error_details=None
    )

    with patch(_PATCH_TARGET, return_value=success_result):
        status = await resolve_override_ai_reconciliation(_ctx(), _override_input())

    assert status.success is True
    assert status.reconciled_at
    assert status.reconciled_at != ""


# --------------------------------------------------------------------------- #
# Requirements 5.1, 5.5 — validation/recording only, no AI matching
# --------------------------------------------------------------------------- #
async def test_override_records_command_with_no_ai_matching() -> None:
    """The override forwards a RECONCILIATION_OVERRIDE command only (Req 5.1, 5.5)."""
    success_result = LedgerCommitResult(
        success=True, aggregate_version=1, error_details=None
    )
    override = _override_input()
    ctx = _ctx()

    with patch(_PATCH_TARGET, return_value=success_result) as mock_commit:
        await resolve_override_ai_reconciliation(ctx, override)

    # The override path forwards the command through commit_transaction only;
    # the module imports no AI/matching dependency, so a single forward with the
    # RECONCILIATION_OVERRIDE command type proves recording-only behaviour.
    mock_commit.assert_called_once()
    call = mock_commit.call_args
    assert call.kwargs["command_type"] == RECONCILIATION_OVERRIDE_COMMAND
    assert call.kwargs["tenant_id"] == ctx.tenant_id
    assert call.kwargs["user_id"] == ctx.user_id
    # The forwarded payload carries the override fields verbatim, never an AI
    # match score or matched-entity decision computed here.
    assert str(override.bank_transaction_id) in call.kwargs["raw_json_payload"]
    assert str(override.matched_system_entity_id) in call.kwargs["raw_json_payload"]


# --------------------------------------------------------------------------- #
# Requirement 5.4 — recording/forwarding failure returns success=False
# --------------------------------------------------------------------------- #
async def test_override_failure_result_returns_success_false() -> None:
    """A downstream-reported failure returns success=False (Req 5.4)."""
    failure_result = LedgerCommitResult(
        success=False,
        aggregate_version=0,
        error_details="Ledger core unreachable at localhost:50051",
    )

    with patch(_PATCH_TARGET, return_value=failure_result):
        status = await resolve_override_ai_reconciliation(_ctx(), _override_input())

    assert status.success is False
    assert status.reconciled_at


async def test_override_raised_exception_degrades_to_success_false() -> None:
    """A raised recording/forwarding error degrades to success=False (Req 5.4)."""
    with patch(_PATCH_TARGET, side_effect=RuntimeError("boom")):
        # Must not propagate the exception.
        status = await resolve_override_ai_reconciliation(_ctx(), _override_input())

    assert status.success is False
    assert status.reconciled_at
