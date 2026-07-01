"""Property-based test for the WS_Chat_Router envelope routing core.

**Property 7: WS routing validity** — for arbitrary envelopes,
``route_chat_envelope`` returns an acknowledgement frame iff ``scope`` is a
supported value (``"bridge"`` or ``"dm"``) AND the scope-required routing key
(``tenant_id`` for ``bridge``, ``recipient_user_id`` for ``dm``) is present and
non-empty; otherwise it returns an error frame and the socket stays open.

    ∀ envelopes e,
        route_chat_envelope(e) is an ack
        ⟺ e.scope ∈ {bridge, dm} ∧ the scope-required routing key is present
          and non-empty.

**Validates: Requirements 7.2, 7.3, 7.4, 7.5, 7.6**
"""

from __future__ import annotations

from typing import Any

from hypothesis import given
from hypothesis import strategies as st

from finops_api.ws_chat import (
    BRIDGE_SCOPE,
    DM_SCOPE,
    route_chat_envelope,
)

# The routing key each supported scope requires to be present and non-empty.
_SCOPE_REQUIRED_KEY = {BRIDGE_SCOPE: "tenant_id", DM_SCOPE: "recipient_user_id"}

# Identifier-like strings, including the empty string so the generator covers
# the "present but empty" routing-key case (Requirement 7.5).
_identifier = st.text(alphabet="abcdefghijklmnopqrstuvwxyz0123456789-_", max_size=12)

# Scope values: the two supported scopes plus arbitrary unsupported strings and
# non-string junk to exercise the unsupported-scope path (Requirement 7.4).
_scope_value = st.one_of(
    st.sampled_from([BRIDGE_SCOPE, DM_SCOPE]),
    st.text(max_size=10),
    st.none(),
    st.integers(),
    st.booleans(),
)

# Values that may appear under a routing key: strings (possibly empty) plus
# non-string junk so "present but wrong type" is treated as missing.
_routing_value = st.one_of(_identifier, st.none(), st.integers(), st.booleans())

# Routing dicts vary which keys are present/absent and their value types. The
# keys cover both scope-required keys plus an unrelated key.
_routing_dict = st.dictionaries(
    keys=st.sampled_from(["tenant_id", "recipient_user_id", "other"]),
    values=_routing_value,
    max_size=3,
)

# A "routing" field that may be a proper dict, missing entirely, or junk.
_routing_field = st.one_of(_routing_dict, st.none(), st.integers(), st.text(max_size=5))


@st.composite
def _envelopes(draw: st.DrawFn) -> Any:
    """Generate arbitrary envelopes spanning the full input space.

    Produces, with varying probability:
      * non-dict inputs (str/int/list/None) — invalid envelope (Req 7.6),
      * dicts with no ``scope`` field — invalid envelope (Req 7.6),
      * dicts with supported/unsupported/non-string ``scope`` values,
      * varying ``routing`` shapes (present/absent/empty/wrong-type keys).
    """
    shape = draw(st.integers(min_value=0, max_value=4))

    # Non-dict inputs — these must always be treated as invalid envelopes.
    if shape == 0:
        return draw(
            st.one_of(
                st.none(),
                st.integers(),
                st.text(max_size=8),
                st.lists(st.integers(), max_size=3),
            )
        )

    envelope: dict[str, Any] = {}

    # Dict without a ``scope`` key (shape == 1) vs. with one (shape >= 2).
    if shape != 1:
        envelope["scope"] = draw(_scope_value)

    # Optionally attach a routing field of varying shape/validity.
    if draw(st.booleans()):
        envelope["routing"] = draw(_routing_field)

    # Optional unrelated envelope fields to add noise.
    if draw(st.booleans()):
        envelope["action"] = draw(st.text(max_size=8))
    if draw(st.booleans()):
        envelope["payload"] = draw(st.dictionaries(st.text(max_size=4), st.integers(), max_size=2))

    return envelope


def _expected_is_ack(envelope: Any) -> bool:
    """Independent oracle: does this envelope satisfy the routing predicate?

    Mirrors the specification (not the implementation): an ack is expected iff
    the envelope is a dict carrying a supported ``scope`` whose scope-required
    routing key is present in a ``routing`` mapping and is a non-empty string.
    """
    if not isinstance(envelope, dict) or "scope" not in envelope:
        return False

    scope = envelope.get("scope")
    if scope not in _SCOPE_REQUIRED_KEY:
        return False

    routing = envelope.get("routing")
    if not isinstance(routing, dict):
        return False

    value = routing.get(_SCOPE_REQUIRED_KEY[scope])
    return isinstance(value, str) and len(value) > 0


@given(_envelopes())
def test_route_chat_envelope_acks_iff_scope_and_routing_key_valid(envelope: Any) -> None:
    """ack ⟺ supported scope ∧ non-empty scope-required routing key."""
    result = route_chat_envelope(envelope)

    # The result is always a status frame, never an exception.
    assert isinstance(result, dict)
    assert result.get("status") in {"routed", "error"}

    expected_ack = _expected_is_ack(envelope)
    is_ack = result.get("status") == "routed"

    # The core biconditional: routed iff the predicate holds.
    assert is_ack == expected_ack

    if is_ack:
        # A routed ack echoes the originating (supported) scope (Req 7.2, 7.3).
        assert result.get("scope") == envelope["scope"]
    else:
        # Error frames carry a detail and never an ack scope (Req 7.4–7.6).
        assert "detail" in result
