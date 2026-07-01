"""EXAMPLE test for copilot perimeter reuse and BOLA enforcement (spec 5, task 14.2).

**EXAMPLE:** the copilot operations wired onto the assembled Strawberry schema
(:data:`finops_api.graphql_schema.schema`) reuse the existing perimeter exactly:

* They require the ``Auth_Guard``-produced :class:`~finops_api.auth.TenantContext`
  (a missing context yields an ``UNAUTHENTICATED`` GraphQL error before the
  resolver runs), and
* They enforce the BOLA ``tenantId`` check via
  :class:`~finops_api.graphql_schema.TenantContextRequired` (a ``tenantId``
  argument that does not match the resolved context yields a ``FORBIDDEN``
  GraphQL error before the resolver runs).

In both perimeter-rejected cases the :class:`~finops_api.copilot.engine.CopilotEngine`
is **never invoked** — proving the guard runs ahead of the resolver and the AI
subsystem cannot be reached without a valid, matching context. With a valid
context and a matching ``tenantId`` the resolver runs and delegates to the
engine. This test exercises both a copilot query (``copilotSuggestions``) and a
copilot mutation (``copilotSuggest``).

It also asserts the existing ``/ws/chat`` human-messaging contract is **unchanged**:
the WebSocket route is still mounted on the assembled FastAPI app at ``/ws/chat``
bound to the original :func:`~finops_api.ws_chat.ws_chat` handler, and its pure
routing core (:func:`~finops_api.ws_chat.route_chat_envelope`) still behaves as
before. This task wires copilot fields onto the GraphQL surface only; it does
not touch the realtime contract (Req 6.6).

The engine is substituted through the single construction seam
(:func:`~finops_api.copilot.graphql.reset_engine`) with a recording stub, so the
test is fast and network-free: no database connection is opened and no
``LM_Backend`` is required (the perimeter guard is what is under test here, not
engine behavior).

Validates: Requirements 6.6
"""

from __future__ import annotations

import uuid
from collections.abc import Iterator

import pytest

from finops_api.auth import TenantContext
from finops_api.copilot.graphql import reset_engine
from finops_api.copilot.models import Suggestion
from finops_api.graphql_schema import schema

# A fixed acting tenant. The BOLA check compares the operation's ``tenantId``
# argument against this resolved context's ``tenant_id``.
_ACTING_TENANT_ID = "11111111-1111-1111-1111-111111111111"
_OTHER_TENANT_ID = "22222222-2222-2222-2222-222222222222"


class _RecordingEngine:
    """A stub :class:`CopilotEngine` that records calls without any I/O.

    Only the two methods the exercised resolvers delegate to are implemented;
    each appends to :attr:`calls` so the test can assert whether the engine was
    reached. No database connection is opened and no ``LM_Backend`` is bound.
    """

    def __init__(self) -> None:
        self.calls: list[tuple] = []

    async def list_suggestions(self, ctx: TenantContext) -> list[Suggestion]:
        """Record the read and return an empty advisory list."""
        self.calls.append(("list_suggestions", ctx))
        return []

    async def suggest(self, ctx: TenantContext, request) -> Suggestion:  # noqa: ANN001
        """Record the request and return a minimal advisory suggestion."""
        self.calls.append(("suggest", ctx, request))
        return Suggestion(
            suggestion_type=request.suggestion_type,
            payload={"suggested_account": "6000-Meals"},
            proposed_amount=request.proposed_amount,
            status="PENDING",
            id=uuid.uuid4(),
        )


@pytest.fixture
def engine() -> Iterator[_RecordingEngine]:
    """Install a recording stub engine via the construction seam, then clear it."""
    stub = _RecordingEngine()
    reset_engine(stub)  # type: ignore[arg-type]
    try:
        yield stub
    finally:
        reset_engine(None)


def _context(tenant_id: str | None) -> dict:
    """Build a GraphQL context dict mirroring ``main.py``'s ``context_getter``.

    A ``tenant_id`` of ``None`` models the Auth_Guard resolving no context (an
    unauthenticated request); otherwise a fully-formed acting context is built.
    """
    if tenant_id is None:
        return {"tenant_context": None}
    ctx = TenantContext(
        user_id="user-1",
        tenant_id=tenant_id,
        schema_name="t_1",
        scopes=["ledger:write", "invoice:approve"],
    )
    return {"tenant_context": ctx}


def _error_code(result) -> str | None:  # noqa: ANN001
    """Return the GraphQL error ``extensions.code`` of the first error, if any."""
    if not result.errors:
        return None
    return (result.errors[0].extensions or {}).get("code")


_SUGGESTIONS_QUERY = """
query($tid: ID!) {
  copilotSuggestions(tenantId: $tid) { id }
}
"""

_SUGGEST_MUTATION = """
mutation($tid: ID!, $input: CopilotSuggestInput!) {
  copilotSuggest(tenantId: $tid, input: $input) {
    id
    suggestionType
    proposedAmount
    status
  }
}
"""


# --------------------------------------------------------------------------- #
# (1) Missing tenant context → UNAUTHENTICATED, engine never invoked
# --------------------------------------------------------------------------- #
async def test_copilot_query_without_context_is_unauthenticated(
    engine: _RecordingEngine,
) -> None:
    """A copilot query without a resolved context is UNAUTHENTICATED (Req 6.6)."""
    result = await schema.execute(
        _SUGGESTIONS_QUERY,
        variable_values={"tid": _ACTING_TENANT_ID},
        context_value=_context(None),
    )

    assert _error_code(result) == "UNAUTHENTICATED"
    # The guard rejected the operation before the resolver ran.
    assert result.data is None or result.data.get("copilotSuggestions") is None
    # The Auth_Guard gate ran ahead of the resolver: the engine was never reached.
    assert engine.calls == []


async def test_copilot_mutation_without_context_is_unauthenticated(
    engine: _RecordingEngine,
) -> None:
    """A copilot mutation without a resolved context is UNAUTHENTICATED (Req 6.6)."""
    result = await schema.execute(
        _SUGGEST_MUTATION,
        variable_values={
            "tid": _ACTING_TENANT_ID,
            "input": {"transactionText": "Team lunch", "proposedAmount": "1200.0000"},
        },
        context_value=_context(None),
    )

    assert _error_code(result) == "UNAUTHENTICATED"
    assert engine.calls == []


# --------------------------------------------------------------------------- #
# (2) Mismatched tenantId (BOLA) → FORBIDDEN, engine never invoked
# --------------------------------------------------------------------------- #
async def test_copilot_query_with_mismatched_tenant_is_forbidden(
    engine: _RecordingEngine,
) -> None:
    """A copilot query whose tenantId mismatches the context is FORBIDDEN (Req 6.6)."""
    result = await schema.execute(
        _SUGGESTIONS_QUERY,
        # Valid context for the acting tenant, but the argument names another.
        variable_values={"tid": _OTHER_TENANT_ID},
        context_value=_context(_ACTING_TENANT_ID),
    )

    assert _error_code(result) == "FORBIDDEN"
    # BOLA boundary rejected the operation before the resolver ran.
    assert engine.calls == []


async def test_copilot_mutation_with_mismatched_tenant_is_forbidden(
    engine: _RecordingEngine,
) -> None:
    """A copilot mutation whose tenantId mismatches the context is FORBIDDEN (Req 6.6)."""
    result = await schema.execute(
        _SUGGEST_MUTATION,
        variable_values={
            "tid": _OTHER_TENANT_ID,
            "input": {"transactionText": "Team lunch", "proposedAmount": "1200.0000"},
        },
        context_value=_context(_ACTING_TENANT_ID),
    )

    assert _error_code(result) == "FORBIDDEN"
    assert engine.calls == []


# --------------------------------------------------------------------------- #
# (3) Valid, matching context → resolver runs and delegates to the engine
# --------------------------------------------------------------------------- #
async def test_copilot_query_with_matching_context_delegates_to_engine(
    engine: _RecordingEngine,
) -> None:
    """A matching context lets the query reach the engine under the acting ctx (Req 6.6)."""
    result = await schema.execute(
        _SUGGESTIONS_QUERY,
        variable_values={"tid": _ACTING_TENANT_ID},
        context_value=_context(_ACTING_TENANT_ID),
    )

    assert result.errors is None
    assert result.data == {"copilotSuggestions": []}
    # The resolver ran and delegated to the engine exactly once, under a context
    # whose tenant_id is the acting (matching) tenant — never a client-supplied id.
    assert len(engine.calls) == 1
    name, ctx = engine.calls[0]
    assert name == "list_suggestions"
    assert ctx.tenant_id == _ACTING_TENANT_ID


async def test_copilot_mutation_with_matching_context_delegates_to_engine(
    engine: _RecordingEngine,
) -> None:
    """A matching context lets the mutation reach the engine and return its output (Req 6.6)."""
    result = await schema.execute(
        _SUGGEST_MUTATION,
        variable_values={
            "tid": _ACTING_TENANT_ID,
            "input": {"transactionText": "Team lunch", "proposedAmount": "1200.0000"},
        },
        context_value=_context(_ACTING_TENANT_ID),
    )

    assert result.errors is None
    data = result.data["copilotSuggest"]
    assert data["status"] == "PENDING"
    # Monetary amount round-trips as an exact Monetary_String (never a float).
    assert data["proposedAmount"] == "1200.0000"

    # The resolver ran and delegated to the engine under the acting context.
    assert len(engine.calls) == 1
    name, ctx, request = engine.calls[0]
    assert name == "suggest"
    assert ctx.tenant_id == _ACTING_TENANT_ID
    # The untrusted transaction text is forwarded to the engine as request data.
    assert request.transaction_text == "Team lunch"
    assert request.proposed_amount == "1200.0000"


# --------------------------------------------------------------------------- #
# /ws/chat human-messaging contract is unchanged (Req 6.6)
# --------------------------------------------------------------------------- #
def _walk_routes(routes) -> Iterator[object]:  # noqa: ANN001
    """Yield every route reachable from ``routes``, descending into included routers.

    In this FastAPI/Starlette version, ``app.include_router(...)`` records the
    inclusion as an ``_IncludedRouter`` mount object (``path is None``) rather
    than flattening the nested routes into top-level entries. A flat scan of
    ``app.routes`` therefore never observes the ``/ws/chat`` ``WebSocketRoute``,
    even though the contract is fully mounted. To verify the real contract we
    descend into every nested surface a route may expose:

    * ``route.routes`` — a sub-application/router that lists its own routes;
    * ``route.original_router.routes`` — the router handed to
      ``include_router`` (how ``_IncludedRouter`` exposes its children);
    * ``route.app.routes`` — a mounted ASGI sub-application's routes.
    """
    seen: set[int] = set()

    def _descend(items) -> Iterator[object]:  # noqa: ANN001
        for route in items:
            if id(route) in seen:
                continue
            seen.add(id(route))
            yield route
            for nested in (
                getattr(route, "routes", None),
                getattr(getattr(route, "original_router", None), "routes", None),
                getattr(getattr(route, "app", None), "routes", None),
            ):
                if nested:
                    yield from _descend(nested)

    yield from _descend(routes)


def _is_websocket_route(route) -> bool:  # noqa: ANN001
    """True for a WebSocket route across Starlette/FastAPI route class variants."""
    # Starlette exposes ``WebSocketRoute``; FastAPI wraps it as
    # ``APIWebSocketRoute``. Both carry ``WebSocket`` in the class name and do
    # not define an HTTP ``methods`` set, which distinguishes them from HTTP
    # routes without importing version-specific private classes.
    name = type(route).__name__
    return "WebSocket" in name and getattr(route, "methods", None) is None


def test_ws_chat_route_is_present_and_unchanged() -> None:
    """The ``/ws/chat`` WebSocket contract is left untouched by the copilot wiring (Req 6.6)."""
    # Importing the assembled app must not require a database or LM; it mounts
    # both the GraphQL surface (with copilot fields) and the realtime router.
    from finops_api.main import app
    from finops_api.ws_chat import route_chat_envelope, router as ws_chat_router, ws_chat

    # The WebSocket route is still mounted at /ws/chat, bound to the original
    # handler — the copilot wiring added GraphQL fields only. We recurse into
    # included routers so a nested (non-flattened) inclusion is still observed.
    ws_routes = [
        route
        for route in _walk_routes(app.routes)
        if getattr(route, "path", None) == "/ws/chat"
        and _is_websocket_route(route)
        and getattr(route, "endpoint", None) is ws_chat
    ]
    assert len(ws_routes) == 1

    # Robust contract check independent of how the app flattens inclusions: the
    # ws_chat router itself still owns exactly the "/ws/chat" WebSocket route
    # bound to the original handler, and main.py's app includes that router.
    router_ws_routes = [
        route
        for route in ws_chat_router.routes
        if getattr(route, "path", None) == "/ws/chat"
        and _is_websocket_route(route)
        and getattr(route, "endpoint", None) is ws_chat
    ]
    assert len(router_ws_routes) == 1
    # The assembled app includes the ws_chat router (its routes are reachable).
    assert any(route is router_ws_routes[0] for route in _walk_routes(app.routes))

    # The pure routing core still behaves as specified: a valid bridge envelope
    # is acknowledged as routed; an unsupported scope is rejected.
    assert route_chat_envelope(
        {"scope": "bridge", "routing": {"tenant_id": "tenant-1"}}
    ) == {"status": "routed", "scope": "bridge"}
    assert route_chat_envelope({"scope": "carrier", "routing": {}})["status"] == "error"
