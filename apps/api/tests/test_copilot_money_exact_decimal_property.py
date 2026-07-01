"""Fast property test for exact-decimal money end to end.

# Feature: ai-copilot-dspy, Property 10: Proposed money is exact decimal end to end

This is a fast, in-process property test (Hypothesis, >=100 iterations; no DB,
no network) covering the design's **Property 10**. For any amount across the
``NUMERIC(28,4)`` domain (both signs, extreme magnitudes — up to 24 integer
digits and 4 fractional digits), the value as it is read from grounding,
proposed in a record, or handed to a command is carried as a ``Monetary_String``
that preserves exactly four fractional digits and is **never** typed as, parsed
into, or routed through a binary float.

The property exercises the three boundaries a proposed amount actually crosses,
using the production code paths directly (no mocks, no fakes of the logic under
test):

* **Grounding read boundary** —
  :func:`finops_api.copilot.grounding._format_monetary` renders a ``Decimal``
  read from a ``NUMERIC(28,4)`` column as a four-digit ``Monetary_String`` using
  only ``Decimal`` arithmetic.
* **Record persistence boundary** —
  :func:`finops_api.copilot.store._money_to_decimal` /
  :func:`finops_api.copilot.store._money_to_string` convert the
  ``Monetary_String`` to/from the exact ``NUMERIC(28,4)`` ``Decimal`` the store
  persists, quantizing with ``Decimal("0.0001")`` (no float).
* **Command boundary** — :func:`finops_api.copilot.command_gate._assert_no_float`
  accepts a :class:`~finops_api.copilot.models.ScopeGatedAction` payload whose
  amount is a ``Monetary_String`` and **rejects** (``ValueError``) the same
  payload carrying the amount as a Python ``float`` anywhere in the tree —
  structurally proving money can never route through IEEE-754.

Why exact equality across the *extreme* domain proves "never a float": a 64-bit
IEEE-754 ``float`` has ~15–17 significant decimal digits, so any value with more
than ~17 significant digits (this domain reaches 28) cannot round-trip through a
``float`` without loss. Asserting byte-exact string round-trips and exact
``Decimal`` equality across the full 28-digit domain therefore fails if any
float conversion were introduced on these paths.

_Validates: Requirements 4.5, 8.7, 14.1, 14.2, 14.3, 14.4_
"""

from __future__ import annotations

import re
from decimal import Decimal

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.copilot.command_gate import _assert_no_float
from finops_api.copilot.grounding import _format_monetary
from finops_api.copilot.models import ScopeGatedAction
from finops_api.copilot.store import _money_to_decimal, _money_to_string

# >=100 iterations as required by the property; deadline disabled because the
# extreme-magnitude Decimal arithmetic is cheap but Hypothesis shrinking on the
# wide integer domain can occasionally exceed the default per-example deadline.
_PBT_SETTINGS = settings(max_examples=200, deadline=None)

#: The four-fractional-digit quantum of the ``NUMERIC(28,4)`` domain.
_QUANTUM = Decimal("0.0001")

#: A ``Monetary_String`` is an optionally-signed integer part followed by
#: exactly four fractional digits — never scientific notation, never a float.
_MONETARY_RE = re.compile(r"^-?\d+\.\d{4}$")


@st.composite
def money_decimals(draw: st.DrawFn) -> Decimal:
    """Draw a ``Decimal`` spanning the full ``NUMERIC(28, 4)`` domain.

    ``NUMERIC(28, 4)`` stores 28 significant digits with scale 4 — up to 24
    integer digits and 4 fractional digits. Each value is built from a signed
    unscaled integer with up to ``24 + places`` digits, scaled down by
    ``places ∈ 0..4`` fractional digits, so the result has at most 24 integer
    digits and at most 4 fractional digits (both signs, including extreme
    magnitudes). Because every value already fits in four fractional digits,
    quantizing to ``0.0001`` is exact (no rounding), keeping the round-trip
    equality assertions unambiguous.
    """
    places = draw(st.integers(min_value=0, max_value=4))
    max_unscaled = 10 ** (24 + places) - 1
    unscaled = draw(st.integers(min_value=-max_unscaled, max_value=max_unscaled))
    return Decimal(unscaled).scaleb(-places)


def _assert_four_fractional_digits(monetary: str) -> None:
    """Assert ``monetary`` is a ``Monetary_String`` with exactly four decimals."""
    assert isinstance(monetary, str)
    assert _MONETARY_RE.match(monetary), (
        f"{monetary!r} is not a four-fractional-digit Monetary_String"
    )
    # Exactly four characters after the single decimal point.
    assert len(monetary.split(".", 1)[1]) == 4


# --------------------------------------------------------------------------- #
# Property 10 — grounding read + record persistence round-trip exactly,
#               never via a binary float.
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(amount=money_decimals())
def test_money_roundtrips_as_exact_decimal_string_end_to_end(amount: Decimal) -> None:
    """Grounding/store carry money as an exact 4-digit string (Req 14.1, 14.2, 14.3)."""
    expected = amount.quantize(_QUANTUM)

    # 1) Grounding read boundary: Decimal -> Monetary_String.
    from_grounding = _format_monetary(amount)
    assert from_grounding is not None
    _assert_four_fractional_digits(from_grounding)
    # The rendered string equals the Decimal's exact fixed-point string form.
    assert from_grounding == str(expected)

    # 2) Record persistence boundary: Monetary_String -> Decimal -> Monetary_String.
    as_decimal = _money_to_decimal(from_grounding)
    assert type(as_decimal) is Decimal
    assert not isinstance(as_decimal, float)
    # Exact value preserved with four fractional digits (no float drift).
    assert as_decimal == expected

    back_to_string = _money_to_string(as_decimal)
    assert back_to_string is not None
    _assert_four_fractional_digits(back_to_string)

    # The amount survives the full grounding -> store -> read round-trip byte-exact.
    assert back_to_string == from_grounding == str(expected)


# --------------------------------------------------------------------------- #
# Property 10 — None passes through as None on every monetary boundary.
# --------------------------------------------------------------------------- #
def test_absent_amount_is_carried_as_none_everywhere() -> None:
    """A NULL monetary column carries as ``None``, never coerced to a number."""
    assert _format_monetary(None) is None
    assert _money_to_decimal(None) is None
    assert _money_to_string(None) is None


# --------------------------------------------------------------------------- #
# Property 10 — a Monetary_String payload passes the command gate while the
#               same amount as a Python float is REJECTED.
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(amount=money_decimals())
def test_monetary_string_passes_gate_but_float_is_rejected(amount: Decimal) -> None:
    """Money reaches the command path only as a string, never a float (Req 8.7, 14.4)."""
    monetary = _format_monetary(amount)
    assert monetary is not None

    # A ScopeGatedAction whose payload carries the amount as a Monetary_String —
    # including nested inside a list of journal lines — passes the no-float guard.
    string_action = ScopeGatedAction(
        name="bookManualJournalEntry",
        payload={
            "memo": "advisory entry",
            "amount": monetary,
            "lines": [
                {"account": "1000", "debit": monetary, "credit": "0.0000"},
                {"account": "6000", "debit": "0.0000", "credit": monetary},
            ],
        },
        aggregate_id="11111111-1111-1111-1111-111111111111",
        expected_version=0,
    )
    # Must not raise: every monetary value is a string.
    _assert_no_float(string_action.payload)

    # The same amount carried as a binary float (top-level) is rejected.
    float_action_top = ScopeGatedAction(
        name="bookManualJournalEntry",
        payload={"memo": "bad", "amount": float(amount)},
        aggregate_id="11111111-1111-1111-1111-111111111111",
        expected_version=0,
    )
    with pytest.raises(ValueError):
        _assert_no_float(float_action_top.payload)

    # And a float nested inside a list element is rejected just the same, proving
    # the guard rejects floats anywhere in the payload tree.
    float_action_nested = ScopeGatedAction(
        name="bookManualJournalEntry",
        payload={
            "memo": "bad",
            "lines": [{"account": "1000", "debit": float(amount), "credit": "0.0000"}],
        },
        aggregate_id="11111111-1111-1111-1111-111111111111",
        expected_version=0,
    )
    with pytest.raises(ValueError):
        _assert_no_float(float_action_nested.payload)


# --------------------------------------------------------------------------- #
# Property 10 — the carried Monetary_String preserves exactly four fractional
#               digits for any in-domain amount.
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(amount=money_decimals())
def test_carried_monetary_string_preserves_four_fractional_digits(
    amount: Decimal,
) -> None:
    """Any in-domain amount carries with exactly four fractional digits (Req 14.1)."""
    monetary = _format_monetary(amount)
    assert monetary is not None
    _assert_four_fractional_digits(monetary)

    # The carried string remains a four-digit Monetary_String after a store
    # round-trip, and is never a float at any point.
    round_tripped = _money_to_string(_money_to_decimal(monetary))
    assert round_tripped is not None
    _assert_four_fractional_digits(round_tripped)
