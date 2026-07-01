"""Property test — Property 8: Monetary string passthrough.

This module validates that the GraphQL perimeter (``apps/api``) returns monetary
fields **verbatim** as strings, with no IEEE-754 / floating-point mutation, for
*arbitrary* monetary strings (Requirements 6.5, 6.6).

Strategy
--------
The production resolvers (``graphql_schema.Query``) return hardcoded sample
data, so they cannot by themselves exercise *arbitrary* Hypothesis-generated
inputs. To prove verbatim passthrough across the whole input space we build a
**minimal schema that reuses the real perimeter building blocks**:

* the real :class:`~finops_api.graphql_schema.AccountBalance` and
  :class:`~finops_api.graphql_schema.LedgerEntry` output types (whose monetary
  fields are typed as the GraphQL ``String`` scalar), and
* the real :class:`~finops_api.graphql_schema.TenantContextRequired` permission
  guard, satisfied with a matching :class:`~finops_api.auth.TenantContext`.

A Hypothesis-generated monetary string is injected through the resolver, the
schema is executed via Strawberry's real serialization path, and the value that
comes back out is asserted to be **byte-for-byte identical** to the source.

A companion introspection check asserts that the *production* ``schema`` types
every monetary field as ``String`` (Requirement 6.6), so the contract this
property relies on is the one actually shipped.
"""

from __future__ import annotations

import strawberry
from hypothesis import given
from hypothesis import strategies as st

from finops_api.auth import TenantContext
from finops_api.graphql_schema import (
    AccountBalance,
    LedgerEntry,
    TenantContextRequired,
    schema as production_schema,
)

# A stable tenant id used for both the resolver argument and the injected
# context so the TenantContextRequired guard authorizes the operation.
_TENANT_ID = "tenant-passthrough-test"

# The resolver reads the monetary value to return from this single-key holder.
# Using a module-level holder (rather than rebuilding the schema per example)
# keeps the Strawberry schema construction out of the Hypothesis hot loop while
# still letting each generated example flow through the real serializer.
_INJECTED: dict[str, str] = {"value": ""}


@strawberry.type
class _MoneyProbeQuery:
    """A minimal query reusing the real money types and the real guard.

    Both fields are guarded by the production
    :class:`TenantContextRequired` permission and return the currently injected
    monetary string through the real ``String``-typed monetary fields.
    """

    @strawberry.field(permission_classes=[TenantContextRequired])
    def probe_balance(
        self, info: strawberry.Info, tenant_id: strawberry.ID
    ) -> AccountBalance:
        return AccountBalance(
            account_id=strawberry.ID("probe"),
            account_number="probe",
            account_name="probe",
            balance=_INJECTED["value"],
        )

    @strawberry.field(permission_classes=[TenantContextRequired])
    def probe_ledger_entry(
        self, info: strawberry.Info, tenant_id: strawberry.ID
    ) -> LedgerEntry:
        return LedgerEntry(
            id=strawberry.ID("probe"),
            posted_at="2026-01-01T00:00:00Z",
            description="probe",
            debits=_INJECTED["value"],
            credits=_INJECTED["value"],
        )


_probe_schema = strawberry.Schema(query=_MoneyProbeQuery)


def _matching_context() -> dict[str, TenantContext]:
    """Build an execution context the guard will accept for ``_TENANT_ID``."""
    return {
        "tenant_context": TenantContext(
            user_id="user-1",
            tenant_id=_TENANT_ID,
            schema_name="schema_1",
            scopes=[],
        )
    }


# --------------------------------------------------------------------------- #
# Monetary-string generator
# --------------------------------------------------------------------------- #
# Decimal-shaped monetary strings, deliberately biased toward values that a
# float round-trip would corrupt: long integer parts, high-precision fractional
# parts, leading/trailing zeros, and signs. Generating these as raw strings
# (never via float) is the whole point — the field must hand them back unchanged.
_decimal_money = st.from_regex(r"\A-?(0|[1-9][0-9]{0,29})(\.[0-9]{1,30})?\Z")

# A handful of explicit adversarial cases that classic float parsing mangles
# (precision loss, trailing-zero loss, exponent rewriting, etc.).
_adversarial_money = st.sampled_from(
    [
        "0.10",
        "0.1000000000000000000000000",
        "1042530.55",
        "-318204.10",
        "9007199254740993",  # 2**53 + 1 — not representable as float64
        "100000000000000000.000000000001",
        "0.30000000000000004",
        "1e10",
        "00100.00100",
        "-0.00",
    ]
)

monetary_strings = st.one_of(_decimal_money, _adversarial_money)


# --------------------------------------------------------------------------- #
# Property 8: Monetary string passthrough
# Validates: Requirements 6.5, 6.6
# --------------------------------------------------------------------------- #
@given(value=monetary_strings)
def test_balance_string_is_returned_verbatim(value: str) -> None:
    """∀ monetary strings: ``balance`` is returned byte-for-byte unchanged.

    **Validates: Requirements 6.5, 6.6**
    """
    _INJECTED["value"] = value
    result = _probe_schema.execute_sync(
        "query($t: ID!) { probeBalance(tenantId: $t) { balance } }",
        variable_values={"t": _TENANT_ID},
        context_value=_matching_context(),
    )

    assert result.errors is None, result.errors
    assert result.data is not None
    returned = result.data["probeBalance"]["balance"]
    # Identical string, not merely numerically equal — no float parse/round.
    assert returned == value
    assert isinstance(returned, str)


@given(value=monetary_strings)
def test_ledger_debits_credits_returned_verbatim(value: str) -> None:
    """∀ monetary strings: ``debits``/``credits`` are returned unchanged.

    **Validates: Requirements 6.5, 6.6**
    """
    _INJECTED["value"] = value
    result = _probe_schema.execute_sync(
        "query($t: ID!) { probeLedgerEntry(tenantId: $t) { debits credits } }",
        variable_values={"t": _TENANT_ID},
        context_value=_matching_context(),
    )

    assert result.errors is None, result.errors
    assert result.data is not None
    entry = result.data["probeLedgerEntry"]
    assert entry["debits"] == value
    assert entry["credits"] == value


# --------------------------------------------------------------------------- #
# Contract anchor: the PRODUCTION schema types money fields as String (Req 6.6)
# --------------------------------------------------------------------------- #
def test_production_schema_types_monetary_fields_as_string() -> None:
    """Every monetary field on the shipped schema is the ``String`` scalar.

    This anchors the passthrough property to the real contract: verbatim
    passthrough is only meaningful because these fields are ``String`` (not a
    numeric scalar subject to IEEE-754 rounding).

    **Validates: Requirement 6.6**
    """
    sdl = production_schema.as_str()

    # Output types.
    assert "balance: String!" in sdl
    assert "debits: String!" in sdl
    assert "credits: String!" in sdl
    # Input type (camelCased in SDL).
    assert "debitAmount: String!" in sdl
    assert "creditAmount: String!" in sdl
