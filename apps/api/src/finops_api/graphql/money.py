"""Exact-decimal money rendering at the GraphQL boundary.

This module owns the single, pure boundary function that turns a monetary
``Decimal`` read from a ``NUMERIC(28,4)`` column into the exact string the
GraphQL surface emits as a ``Monetary_String`` (for example ``"1200.0000"``).

The cross-cutting invariant is that **money is exact decimal, never binary
float** (Requirements 2.3, 3.3, 12.1, 12.2). Every value is quantized with
``Decimal`` arithmetic to exactly four fractional digits and stringified
directly; no value is ever constructed from or routed through an IEEE-754
``float``. Because the input originates from a ``NUMERIC(28,4)`` column it
already carries at most four fractional digits, so the quantization is
value-preserving across the full magnitude range (up to 24 integer digits) and
both signs — it normalizes the textual form rather than altering the value.

The function is pure and performs no I/O.
"""

from __future__ import annotations

from decimal import Decimal

__all__ = ["FOUR_PLACES", "format_money"]

#: The quantization exponent fixing every ``Monetary_String`` to exactly four
#: fractional digits, matching the database ``NUMERIC(28,4)`` scale.
FOUR_PLACES = Decimal("0.0001")


def format_money(value: Decimal) -> str:
    """Render a monetary ``Decimal`` as an exact four-decimal ``Monetary_String``.

    Quantizes ``value`` to exactly four fractional digits using ``Decimal``
    arithmetic and returns its string form. The value originates from a
    ``NUMERIC(28,4)`` column, so it already has at most four fractional digits
    and the quantization is value-preserving (it pads, never rounds away
    significant digits) across the full magnitude range and both signs. No
    value is constructed from or routed through a binary ``float``.

    Args:
        value: The exact monetary amount read from a ``NUMERIC(28,4)`` column.

    Returns:
        The amount as a string with exactly four fractional digits, e.g.
        ``"1200.0000"`` or ``"-318204.1000"``.
    """
    return str(value.quantize(FOUR_PLACES))
