"""EXAMPLE assertions for the required-scope table and money typing.

This EXAMPLE test pins two concrete, documented contracts of the GraphQL
perimeter against the live source of truth, complementing the behavioral
property tests:

* **Req 1.1** — :data:`finops_api.graphql.permissions.REQUIRED_SCOPES` binds the
  documented :data:`Operation_Scope` set to each of the five PRD §3.1
  operations: ``getAccountBalances``/``getTransactionLedger``/
  ``getPrivateDocumentUrl`` require ``("ledger:read",)``,
  ``bookManualJournalEntry`` requires ``("ledger:write",)``, and
  ``overrideAiReconciliation`` requires ``("invoice:approve",)``.
* **Req 12.1** — the assembled Strawberry schema keeps every monetary field
  (``AccountBalance.balance``, ``LedgerEntry.debits``, ``LedgerEntry.credits``)
  typed as the GraphQL ``String`` scalar, never a binary floating-point type.
  This is asserted against the rendered schema SDL, which is the exact contract
  clients integrate against.

Validates: Requirements 1.1, 12.1
"""

from __future__ import annotations

from finops_api.graphql.permissions import REQUIRED_SCOPES
from finops_api.graphql_schema import schema


def test_required_scopes_binds_documented_scope_to_each_operation() -> None:
    """``REQUIRED_SCOPES`` maps all five operations to their exact scopes (Req 1.1)."""
    assert REQUIRED_SCOPES == {
        "getAccountBalances": ("ledger:read",),
        "getTransactionLedger": ("ledger:read",),
        "getPrivateDocumentUrl": ("ledger:read",),
        "bookManualJournalEntry": ("ledger:write",),
        "overrideAiReconciliation": ("invoice:approve",),
    }


def test_monetary_fields_are_typed_as_string_in_schema_sdl() -> None:
    """Every monetary field is declared ``String`` in the schema SDL (Req 12.1)."""
    sdl = str(schema)

    # AccountBalance.balance, LedgerEntry.debits, LedgerEntry.credits are all
    # rendered as the GraphQL String scalar (non-null), never a Float.
    assert "balance: String!" in sdl
    assert "debits: String!" in sdl
    assert "credits: String!" in sdl

    # Guard against regression to a binary floating-point monetary type.
    assert "balance: Float" not in sdl
    assert "debits: Float" not in sdl
    assert "credits: Float" not in sdl
