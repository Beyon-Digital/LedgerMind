"""Fast property test for exact-decimal money passthrough.

# Feature: api-graphql-and-realtime, Property 3: Exact-decimal money passthrough

This is a fast, in-process property test (Hypothesis, >=100 iterations; no DB,
no network) covering the design's **Property 3**. For any ``Decimal`` across the
``NUMERIC(28,4)`` domain (up to 24 integer digits and 4 fractional digits, both
signs, extreme magnitudes), :func:`finops_api.graphql.money.format_money`
renders the value quantized to exactly four fractional digits, with the value
preserved exactly and **never** drawn through a binary ``float``.

Why exact equality across the *extreme* domain proves "never a float": a 64-bit
IEEE-754 ``float`` has ~15-17 significant decimal digits, so any value with more
than ~17 significant digits (this domain reaches 28) cannot round-trip through a
``float`` without loss. Asserting byte-exact string rendering and exact
``Decimal`` value preservation across the full 28-digit domain therefore fails
if any ``float`` conversion were introduced on this path. The test itself never
constructs a value from or routes one through ``float``: every amount is built
with pure ``Decimal`` arithmetic from a signed unscaled integer.

**Validates: Requirements 2.3, 3.3, 12.1, 12.2**
"""

from __future__ import annotations

import re
from decimal import Decimal

from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.graphql.money import FOUR_PLACES, format_money

# >=100 iterations as required by the property; deadline disabled because
# Hypothesis shrinking over the wide 28-digit integer domain can occasionally
# exceed the default per-example deadline even though each example is cheap.
_PBT_SETTINGS = settings(max_examples=200, deadline=None)

#: A ``Monetary_String`` is an optionally-signed integer part followed by
#: exactly four fractional digits - never scientific notation, never a float.
_MONETARY_RE = re.compile(r"^-?\d+\.\d{4}$")


@st.composite
def money_decimals(draw: st.DrawFn) -> Decimal:
    """Draw a ``Decimal`` spanning the full ``NUMERIC(28, 4)`` domain.

    ``NUMERIC(28, 4)`` stores 28 significant digits with scale 4 - up to 24
    integer digits and 4 fractional digits. Each value is built from a signed
    unscaled integer with up to ``24 + places`` digits, scaled down by
    ``places in 0..4`` fractional digits via pure ``Decimal`` arithmetic
    (``Decimal.scaleb``), so the result has at most 24 integer digits and at
    most 4 fractional digits (both signs, including extreme magnitudes). No
    value is ever constructed from or routed through a binary ``float``.
    Because every value already fits in four fractional digits, quantizing to
    ``0.0001`` is exact (no rounding), keeping the equality assertions
    unambiguous.
    """
    places = draw(st.integers(min_value=0, max_value=4))
    max_unscaled = 10 ** (24 + places) - 1
    unscaled = draw(st.integers(min_value=-max_unscaled, max_value=max_unscaled))
    return Decimal(unscaled).scaleb(-places)


# --------------------------------------------------------------------------- #
# Property 3 - format_money renders exactly four fractional digits, preserves
#              the value, and never routes through a binary float.
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(amount=money_decimals())
def test_format_money_is_exact_four_decimal_passthrough(amount: Decimal) -> None:
    """∀ Decimal in NUMERIC(28,4): rendered exactly, four decimals, no float.

    **Validates: Requirements 2.3, 3.3, 12.1, 12.2**
    """
    rendered = format_money(amount)

    # Result is a string equal to the value quantized to four fractional digits.
    assert isinstance(rendered, str)
    assert rendered == str(amount.quantize(FOUR_PLACES))

    # Exactly four fractional digits in the rendered Monetary_String.
    assert _MONETARY_RE.match(rendered), (
        f"{rendered!r} is not a four-fractional-digit Monetary_String"
    )
    assert len(rendered.split(".", 1)[1]) == 4

    # Value preservation: parsing the rendered string back yields the same
    # quantized Decimal - and never a float on the way back.
    reparsed = Decimal(rendered)
    assert not isinstance(reparsed, float)
    assert reparsed == amount.quantize(FOUR_PLACES)
    # Quantization on this domain is value-preserving (pads, never rounds away).
    assert reparsed == amount
