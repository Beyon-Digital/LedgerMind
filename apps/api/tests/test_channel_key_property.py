"""Fast property test for deterministic, order-independent channel keys.

# Feature: api-graphql-and-realtime, Property 10: Channel key is deterministic, order-independent, and injective

This is a fast, in-process property test (Hypothesis, >=100 iterations; no DB,
no network) covering the design's **Property 10**. For any two participant
identifier strings ``x`` and ``y``,
:func:`finops_api.realtime.hub.channel_key` returns the topic
``chat:dm:<lo>:<hi>`` where ``(lo, hi)`` are the two ids sorted ascending. This
makes the key:

* **deterministic** - a pure function of the ids, identical across calls;
* **order-independent** - ``channel_key(x, y) == channel_key(y, x)`` so the
  same conversation resolves to one stable topic regardless of who sends first;
* **injective on unordered pairs** - two pairs collide iff they are the same
  unordered pair, i.e. ``sorted([x1, y1]) == sorted([x2, y2])``.

Generators draw both UUID strings (the production identity shape) and generic
strings (to stress order-independence and injectivity beyond the UUID alphabet,
including equal elements and shared substrings).

**Validates: Requirements 9.1, 9.2, 9.3**
"""

from __future__ import annotations

from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.realtime.hub import channel_key

# >=100 iterations as required by the property; deadline disabled so Hypothesis
# shrinking over the string domain never trips the per-example deadline even
# though each example is cheap and pure.
_PBT_SETTINGS = settings(max_examples=200, deadline=None)

#: UUID strings are the production identity shape for participants.
_uuid_strings = st.uuids().map(str)

#: Generic strings stress the format/order/injectivity claims beyond the UUID
#: alphabet (shared prefixes, empty strings, equal pairs). The ``:`` topic
#: separator is excluded because it is reserved by the ``chat:dm:<lo>:<hi>``
#: convention and never appears in a participant id (UUIDs contain no colon);
#: an id carrying the reserved separator could otherwise forge an ambiguous
#: key (``("a:b","c")`` and ``("a","b:c")`` would both render ``...:a:b:c``).
_generic_strings = st.text(
    alphabet=st.characters(blacklist_characters=":"), max_size=24
)

#: Either identity shape - mixed so a single property exercises both.
_participant_ids = st.one_of(_uuid_strings, _generic_strings)


# --------------------------------------------------------------------------- #
# Property 10a - format: channel_key is exactly chat:dm:<lo>:<hi>, sorted asc.
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(x=_participant_ids, y=_participant_ids)
def test_channel_key_has_sorted_chat_dm_format(x: str, y: str) -> None:
    """∀ x, y: channel_key(x, y) == chat:dm:<lo>:<hi> with (lo, hi) sorted asc.

    **Validates: Requirements 9.1, 9.2**
    """
    lo, hi = sorted([x, y])
    assert channel_key(x, y) == f"chat:dm:{lo}:{hi}"


# --------------------------------------------------------------------------- #
# Property 10b - order independence: channel_key(x, y) == channel_key(y, x).
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(x=_participant_ids, y=_participant_ids)
def test_channel_key_is_order_independent(x: str, y: str) -> None:
    """∀ x, y: channel_key(x, y) == channel_key(y, x).

    **Validates: Requirements 9.2**
    """
    assert channel_key(x, y) == channel_key(y, x)


# --------------------------------------------------------------------------- #
# Property 10c - determinism: identical inputs always yield the identical key.
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(x=_participant_ids, y=_participant_ids)
def test_channel_key_is_deterministic(x: str, y: str) -> None:
    """∀ x, y: repeated calls with the same inputs return the same key.

    **Validates: Requirements 9.1**
    """
    assert channel_key(x, y) == channel_key(x, y)


# --------------------------------------------------------------------------- #
# Property 10d - injectivity on unordered pairs: two keys are equal iff the
#                two pairs are the same unordered pair (sorted-pair identity).
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(
    x1=_participant_ids,
    y1=_participant_ids,
    x2=_participant_ids,
    y2=_participant_ids,
)
def test_channel_key_is_injective_on_unordered_pairs(
    x1: str, y1: str, x2: str, y2: str
) -> None:
    """∀ pairs: keys equal iff the unordered pairs are equal.

    Using ``sorted([a, b])`` rather than ``frozenset({a, b})`` keeps the
    comparison correct when the two ids are equal (a frozenset would collapse
    ``{a, a}`` to ``{a}``).

    **Validates: Requirements 9.3**
    """
    same_unordered_pair = sorted([x1, y1]) == sorted([x2, y2])
    same_key = channel_key(x1, y1) == channel_key(x2, y2)
    assert same_unordered_pair == same_key
