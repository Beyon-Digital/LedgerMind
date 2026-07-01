"""EDGE_CASE test for grounding fail-closed on resolver failure.

**EDGE_CASE:** When the ``Connection_Resolver``
(:func:`finops_api.db.connection_resolver.resolve_connection`) fails for the
acting :class:`~finops_api.auth.TenantContext` — raising either a
``TenantResolutionError`` (unknown tenant) or a ``SiloRoutingError`` (a
misconfigured ``ENTERPRISE_SILO`` tenant) — :func:`build_grounding` fails
closed: it raises :class:`~finops_api.copilot.errors.GroundingUnavailableError`
and returns **no** grounding context. No advisory output can be produced
downstream because no :class:`GroundingContext` is ever yielded.

This is a fast, in-process edge-case test — no database and no network are
touched. We monkeypatch ``finops_api.copilot.grounding.resolve_connection`` with
a fake async context manager that raises the chosen resolver error on
``__aenter__``, then assert that :func:`build_grounding` surfaces it as a
``GroundingUnavailableError`` (carrying the acting tenant id) and yields no
context.

_Requirements: 3.6_
"""

from __future__ import annotations

import uuid
from typing import Any

import pytest

from finops_api import copilot
from finops_api.auth import TenantContext
from finops_api.copilot import grounding as grounding_module
from finops_api.copilot.errors import GroundingUnavailableError
from finops_api.copilot.grounding import build_grounding
from finops_api.db.errors import SiloRoutingError, TenantResolutionError


# --- Fakes --------------------------------------------------------------------


class _FailingResolveContext:
    """Async context manager that fails on enter, mimicking the resolver.

    ``resolve_connection`` is an async context manager; when the underlying
    resolution fails it raises before yielding a connection. This fake
    reproduces that exact shape: ``__aenter__`` raises the configured resolver
    error, so the ``async with`` body in :func:`build_grounding` is never
    entered and no connection is ever produced.
    """

    def __init__(self, error: Exception) -> None:
        self._error = error
        self.entered = False

    async def __aenter__(self) -> Any:
        self.entered = True
        raise self._error

    async def __aexit__(self, *_exc: Any) -> bool:  # pragma: no cover - never reached
        return False


def _make_context(tenant_id: str) -> TenantContext:
    """Build a minimal acting context for the given tenant id."""
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=tenant_id,
        schema_name="tenant_irrelevant",
        scopes=[],
    )


# --- EDGE_CASE: fail closed on each resolver failure mode ---------------------


@pytest.mark.parametrize(
    "error_factory",
    [
        pytest.param(TenantResolutionError, id="tenant-resolution-error"),
        pytest.param(SiloRoutingError, id="silo-routing-error"),
    ],
)
async def test_build_grounding_fails_closed_on_resolver_failure(
    monkeypatch: pytest.MonkeyPatch,
    error_factory: type[Exception],
) -> None:
    """A resolver failure yields no grounding and raises GroundingUnavailableError.

    Covers both resolver failure modes for the acting context (an unknown tenant
    via ``TenantResolutionError`` and a misconfigured silo via
    ``SiloRoutingError``). In each case ``build_grounding`` must surface a
    ``GroundingUnavailableError`` and return no :class:`GroundingContext`
    (Requirement 3.6).
    """
    tenant_id = str(uuid.uuid4())
    ctx = _make_context(tenant_id)
    failing_context = _FailingResolveContext(error_factory(tenant_id))

    def _fake_resolve_connection(
        _registry: Any, _catalog: Any, _ctx: TenantContext
    ) -> _FailingResolveContext:
        # The resolver factory itself does not raise; the failure surfaces on
        # ``__aenter__`` exactly as the real resolver does.
        return failing_context

    monkeypatch.setattr(
        grounding_module, "resolve_connection", _fake_resolve_connection
    )

    # ``registry``/``catalog`` are never used because the resolver is faked; any
    # sentinel objects suffice.
    registry: Any = object()
    catalog: Any = object()

    result = None
    with pytest.raises(GroundingUnavailableError) as exc_info:
        result = await build_grounding(registry, catalog, ctx)

    # No grounding context was produced (fail closed).
    assert result is None

    # The resolver was actually entered and the original error is preserved as
    # the cause, while the public failure type is GroundingUnavailableError.
    assert failing_context.entered is True
    assert exc_info.value.tenant_id == tenant_id
    assert isinstance(exc_info.value.__cause__, error_factory)


async def test_grounding_unavailable_error_is_exported() -> None:
    """``GroundingUnavailableError`` is reachable on the copilot package."""
    assert copilot.errors.GroundingUnavailableError is GroundingUnavailableError
