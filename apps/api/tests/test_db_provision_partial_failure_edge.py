"""EDGE_CASE test for startup-pool provisioning partial-failure atomicity.

# Feature: data-persistence-foundation, EDGE_CASE: partial-failure atomicity

**EDGE_CASE:** Inject a fault *during template application* and assert the
tenant is **not** marked provisioned (Requirement 6.5).

``provision_startup_pool_tenant`` follows a strict ordering discipline: it
validates the schema name, ``CREATE SCHEMA IF NOT EXISTS``, applies the
``tenant_template`` to head, and **only after** the template fully applies marks
the tenant provisioned in the ``Global_Catalog`` (the single catalog write that
records ``target_schema_name`` / clears ``db_connection_string``).

This test injects a fault precisely at the template-application step by
monkeypatching ``upgrade_tenant_template`` (as imported into the provisioner
module) to raise. It then asserts:

* the returned :class:`ProvisionResult` has ``success is False`` with an
  ``error`` attributing the failure to template application, and
* the catalog mark step **never ran** — proven structurally by spying on the
  catalog engine's ``begin()`` (the provisioned-marking transaction) and
  asserting it was never opened.

The test is fully in-process and deterministic: no database is contacted. The
pool engine's ``CREATE SCHEMA`` step succeeds (so the fault is isolated to
template application), while the catalog engine detonates if anything other than
the spy bookkeeping touches it.

**Validates: Requirements 6.5**
"""

from __future__ import annotations

import uuid
from typing import Any

import pytest

from finops_api.db.provisioning import schema_provisioner
from finops_api.db.provisioning.schema_provisioner import (
    ProvisionResult,
    provision_startup_pool_tenant,
)

#: A SQL-safe destination schema for the (would-be) provisioned tenant.
_SCHEMA_NAME = "tenant_acme"


# --- Fake pool engine: CREATE SCHEMA succeeds ---------------------------------


class _RecordingConnection:
    """A fake connection that records every executed statement."""

    def __init__(self, owner: "_PoolBeginContext") -> None:
        self._owner = owner

    async def execute(self, statement: Any, *_args: Any, **_kwargs: Any) -> None:
        self._owner.executed.append(statement)
        return None


class _PoolBeginContext:
    """Async context manager mimicking ``AsyncEngine.begin()`` for the pool.

    The ``CREATE SCHEMA IF NOT EXISTS`` step must succeed so the injected fault
    is isolated to template application — this context yields a connection whose
    ``execute`` is a no-op that records the statement.
    """

    def __init__(self) -> None:
        self.executed: list[Any] = []

    async def __aenter__(self) -> _RecordingConnection:
        return _RecordingConnection(self)

    async def __aexit__(self, *_exc: Any) -> bool:
        return False


class _FakePoolEngine:
    """A stand-in ``Tenant_Storage_Pool`` engine for the CREATE SCHEMA step."""

    def __init__(self) -> None:
        self.begin_calls = 0

    def begin(self) -> _PoolBeginContext:
        self.begin_calls += 1
        return _PoolBeginContext()


class _FakeRegistry:
    """A minimal ``EngineRegistry`` stand-in exposing ``tenant_pool_engine``."""

    def __init__(self) -> None:
        self.tenant_pool_engine = _FakePoolEngine()


# --- Spy catalog engine: the mark step must never run -------------------------


class _SpyCatalogEngine:
    """A ``Global_Catalog`` engine that records whether the mark step ran.

    The provisioned-marking write is the *only* catalog operation of the startup
    path and is performed inside ``catalog.begin()``. Spying on ``begin()`` lets
    us prove structurally that the mark step never executed when template
    application fails (Requirement 6.5).
    """

    def __init__(self) -> None:
        self.begin_calls = 0

    def begin(self) -> Any:  # pragma: no cover - must never be called
        self.begin_calls += 1
        raise AssertionError(
            "catalog.begin() was opened — the tenant was marked provisioned "
            "despite a template-application failure (violates Requirement 6.5)"
        )


# --- Fault injection ----------------------------------------------------------


class _InjectedTemplateFault(RuntimeError):
    """The fault deliberately injected during template application."""


async def _raise_during_template(_engine: Any, _schema: str) -> None:
    """Stand-in for ``upgrade_tenant_template`` that fails mid-application."""
    raise _InjectedTemplateFault("simulated fault while applying tenant_template")


# --- EDGE_CASE test -----------------------------------------------------------


async def test_template_fault_leaves_tenant_unprovisioned(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A fault during template application leaves the tenant not provisioned.

    EDGE_CASE (Requirement 6.5): the catalog mark step must never run when the
    template fails partway through.
    """
    tenant_id = uuid.uuid4()
    registry = _FakeRegistry()
    catalog = _SpyCatalogEngine()

    # Inject the fault at the template-application step, by the name the
    # provisioner module resolves at call time.
    monkeypatch.setattr(
        schema_provisioner, "upgrade_tenant_template", _raise_during_template
    )

    result = await provision_startup_pool_tenant(
        registry,  # type: ignore[arg-type]
        catalog,  # type: ignore[arg-type]
        tenant_id=tenant_id,
        schema_name=_SCHEMA_NAME,
    )

    # The outcome is a reported failure, not a raise.
    assert isinstance(result, ProvisionResult)
    assert result.success is False
    assert result.tenant_id == tenant_id
    assert result.schema_name == _SCHEMA_NAME
    assert result.error is not None
    assert "template application failed" in result.error
    assert result.detail is None

    # CREATE SCHEMA ran (fault is isolated to template application)...
    assert registry.tenant_pool_engine.begin_calls == 1

    # ...but the catalog mark step never opened a transaction: the tenant was
    # NOT marked provisioned (Requirement 6.5).
    assert catalog.begin_calls == 0
