"""gRPC mutation and override-perimeter GraphQL resolvers.

This module backs the two ``Mutation`` operations of the inbound adapter
perimeter (PRD §3.1) with their real behaviour:

* :func:`resolve_book_manual_journal_entry` forwards a manual journal entry to
  the Rust ``Ledger_Core`` as a ``CommitTransaction`` RPC (design Flow 1) and
  maps the resulting :class:`~finops_api.ledger_client.LedgerCommitResult` onto
  a :class:`~finops_api.graphql_schema.TransactionStatus`.
* :func:`resolve_override_ai_reconciliation` implements only the *perimeter
  contract* for an AI-reconciliation override (Requirement 5): it
  records/forwards a ``RECONCILIATION_OVERRIDE`` command and returns a
  :class:`~finops_api.graphql_schema.ReconciliationStatus`. The AI matching
  itself is deferred to spec 5 (``ai-copilot-dspy``) — no matching is performed
  here.

Two cross-cutting invariants drive this module:

1. **Money is exact decimal, never binary float.** Each journal line's
   ``debit_amount``/``credit_amount`` is copied **verbatim** as the
   client-supplied string into the gRPC ``raw_json_payload``; the values are
   never parsed into, or routed through, an IEEE-754 ``float`` (Requirements
   4.6, 12.3).
2. **Resolvers never raise for downstream failure.** The reused
   :func:`~finops_api.ledger_client.commit_transaction` already converts a
   ledger rejection, the 5-second deadline, and any transport failure into a
   non-raising :class:`LedgerCommitResult` with ``success = False`` and a
   non-empty ``error_details`` (Requirements 4.4, 4.5). The override resolver
   wraps its recording/forwarding in a guard so a failure yields
   ``success = False`` rather than an unhandled exception (Requirement 5.4).

Authentication, the BOLA tenant boundary, and the RBAC scope check are enforced
by the field guards (``TenantContextRequired`` + ``ScopeRequired``) *before*
either resolver body runs, so these functions assume an already-authorized
:class:`~finops_api.auth.TenantContext`.
"""

from __future__ import annotations

import json
import uuid
from datetime import datetime, timezone

from ..auth import TenantContext
from ..graphql_schema import (
    JournalEntryInput,
    ReconciliationOverrideInput,
    ReconciliationStatus,
    TransactionStatus,
)
from ..ledger_client import commit_transaction

__all__ = [
    "BOOK_JOURNAL_ENTRY_COMMAND",
    "RECONCILIATION_OVERRIDE_COMMAND",
    "resolve_book_manual_journal_entry",
    "resolve_override_ai_reconciliation",
]

#: The domain command name the ledger core expects for a manual journal entry.
#: This corrects the scaffold stub's ``"BookManualJournalEntry"`` to the
#: canonical ``"BOOK_JOURNAL_ENTRY"`` mandated by the design (Requirement 4.1).
BOOK_JOURNAL_ENTRY_COMMAND = "BOOK_JOURNAL_ENTRY"

#: The command name carried when recording/forwarding a reconciliation override
#: at the perimeter (Requirement 5.2). The downstream AI engine (spec 5) is the
#: eventual consumer; here the command is only recorded/forwarded.
RECONCILIATION_OVERRIDE_COMMAND = "RECONCILIATION_OVERRIDE"


def resolve_book_manual_journal_entry(
    ctx: TenantContext, input: JournalEntryInput
) -> TransactionStatus:
    """Forward a manual journal entry to the ledger core and map the outcome.

    The journal entry is serialized into the gRPC ``raw_json_payload`` with each
    line's ``debit_amount``/``credit_amount`` copied **verbatim** as the
    client-supplied string — no float parsing, rounding, or numeric conversion
    (Requirements 4.6, 12.3). The command is forwarded via
    :func:`~finops_api.ledger_client.commit_transaction` with
    ``command_type = "BOOK_JOURNAL_ENTRY"``, ``tenant_id = ctx.tenant_id``, and
    ``user_id = ctx.user_id`` (Requirement 4.1).

    The returned :class:`LedgerCommitResult` is mapped onto a
    :class:`TransactionStatus`: ``success`` from ``is_success``,
    ``aggregate_version`` from ``dynamic_version``, and ``error_details`` from
    ``tracking_error`` on failure / ``None`` on success (Requirements 4.2, 4.3).

    This resolver never raises for a ledger rejection, the 5-second commit
    deadline, or a transport failure: the reused client already degrades each of
    those to a non-raising failure result with a non-empty ``error_details``, so
    every such case surfaces as ``success = False`` with non-null
    ``error_details`` (Requirements 4.4, 4.5).

    Args:
        ctx: The authenticated, BOLA/RBAC-authorized tenant context.
        input: The manual journal entry, with string-encoded line amounts.

    Returns:
        A :class:`TransactionStatus` mapping the ledger core's response.
    """
    # Serialize verbatim; the amounts remain client-supplied strings so no
    # binary-float representation ever touches a monetary value.
    raw_json_payload = json.dumps(
        {
            "description": input.description,
            "value_date": input.value_date,
            "lines": [
                {
                    "account_number": line.account_number,
                    "debit_amount": line.debit_amount,
                    "credit_amount": line.credit_amount,
                }
                for line in input.lines
            ],
        }
    )

    result = commit_transaction(
        tenant_id=ctx.tenant_id,
        user_id=ctx.user_id,
        command_type=BOOK_JOURNAL_ENTRY_COMMAND,
        aggregate_id=str(uuid.uuid4()),
        expected_version=0,
        raw_json_payload=raw_json_payload,
    )

    return TransactionStatus(
        success=result.success,
        aggregate_version=result.aggregate_version,
        error_details=result.error_details,
    )


async def resolve_override_ai_reconciliation(
    ctx: TenantContext, input: ReconciliationOverrideInput
) -> ReconciliationStatus:
    """Record/forward a reconciliation override at the perimeter (no AI match).

    This implements only the perimeter contract (Requirement 5): scope and the
    BOLA tenant boundary are already enforced by the field guards, so this
    resolver validates/authorizes by precondition and then records/forwards a
    ``RECONCILIATION_OVERRIDE`` command carrying the ``bank_transaction_id``,
    the ``matched_system_entity_id``, the ``override_reason``, and the acting
    ``ctx.user_id`` (Requirement 5.2). **No AI-based transaction matching is
    performed** — that is deferred to spec 5 (Requirement 5.5).

    On a successful recording/forwarding the resolver returns a
    :class:`ReconciliationStatus` with ``success = True`` and a ``reconciled_at``
    timestamp (Requirement 5.3). A recording/forwarding failure — whether the
    downstream reports it or raises — is degraded to ``success = False`` rather
    than propagating an unhandled exception (Requirement 5.4).

    Args:
        ctx: The authenticated, BOLA/RBAC-authorized tenant context.
        input: The override pairing a bank transaction with a system entity.

    Returns:
        A :class:`ReconciliationStatus` reflecting whether the override was
        recorded/forwarded.
    """
    reconciled_at = datetime.now(timezone.utc).isoformat()

    # Forward the override as a command. Since no AI engine exists yet (spec 5),
    # the override is recorded/forwarded through the same resilient command path
    # as the ledger mutation, carrying the override fields and the acting user.
    try:
        raw_json_payload = json.dumps(
            {
                "bank_transaction_id": str(input.bank_transaction_id),
                "matched_system_entity_id": str(input.matched_system_entity_id),
                "override_reason": input.override_reason,
                "user_id": ctx.user_id,
            }
        )

        result = commit_transaction(
            tenant_id=ctx.tenant_id,
            user_id=ctx.user_id,
            command_type=RECONCILIATION_OVERRIDE_COMMAND,
            aggregate_id=str(input.bank_transaction_id),
            expected_version=0,
            raw_json_payload=raw_json_payload,
        )
    except Exception:  # noqa: BLE001 - never propagate; degrade to a failure.
        # A recording/forwarding failure must not crash the resolver; surface a
        # graceful ``success = False`` instead (Requirement 5.4).
        return ReconciliationStatus(success=False, reconciled_at=reconciled_at)

    return ReconciliationStatus(success=result.success, reconciled_at=reconciled_at)
