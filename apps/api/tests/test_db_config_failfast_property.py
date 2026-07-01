"""Property-based test for fail-fast connection configuration.

# Feature: data-persistence-foundation, Property 2: Fail-fast on any missing connection variable

**Property:** Starting from a complete, valid environment for *both* the
``GLOBAL_CATALOG`` and ``TENANT_POOL`` prefixes, removing or emptying any single
required connection variable causes ``build_registry()`` to raise a
``PersistenceConfigError`` that names *that exact variable* — and it does so
**before any engine is constructed**.

    ∀ valid env E over the 10 required vars, ∀ single var v ∈ required,
        let E' = E with v removed or emptied,
        build_registry() under E'
            raises PersistenceConfigError(variable_name == v)
          ∧ create_async_engine was never called.

"No engine constructed first" is asserted by replacing
``finops_api.db.config.create_async_engine`` with a spy that records every call
and raises on invocation; the spy's call log must stay empty when the config
error is raised (Requirement 1.4 fail-fast).

This is a fast, pure, in-process test — no database is contacted.

**Validates: Requirements 1.4**
"""

from __future__ import annotations

import string

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st
from pytest import MonkeyPatch

from finops_api.db.config import (
    GLOBAL_CATALOG_PREFIX,
    TENANT_POOL_PREFIX,
    build_registry,
)
from finops_api.db.errors import PersistenceConfigError

# The five per-target suffixes, in the order load_settings checks them.
_SUFFIXES = ("HOST", "PORT", "DB", "USER", "PASSWORD")

#: Every required environment variable across both isolated targets (10 total).
_REQUIRED_VARS = [
    f"{prefix}_{suffix}"
    for prefix in (GLOBAL_CATALOG_PREFIX, TENANT_POOL_PREFIX)
    for suffix in _SUFFIXES
]


# --- Generators ----------------------------------------------------------------

# Non-empty, whitespace-free values for the string parameters. The alphabet has
# no whitespace and min_size >= 1, so str.strip() can never reduce these to "".
_string_value = st.text(
    alphabet=string.ascii_letters + string.digits + "._-",
    min_size=1,
    max_size=24,
)

# Valid PORT values must parse as integers, otherwise load_settings would raise
# for the PORT variable regardless of which variable we intentionally dropped.
_port_value = st.integers(min_value=1, max_value=65535).map(str)

# How a single required variable gets invalidated: removed entirely, set to the
# empty string, or set to whitespace only (all three are "missing or empty").
_drop_mode = st.sampled_from(["delete", "empty", "whitespace"])


@st.composite
def _valid_env(draw: st.DrawFn) -> dict[str, str]:
    """Build a complete, valid env map for all 10 required variables."""
    env: dict[str, str] = {}
    for var in _REQUIRED_VARS:
        if var.endswith("_PORT"):
            env[var] = draw(_port_value)
        else:
            env[var] = draw(_string_value)
    return env


class _EngineSpy:
    """Records every ``create_async_engine`` call and refuses to build one.

    If construction is ever attempted before configuration is validated, the
    spy raises immediately so the failure is unmistakable, and the recorded
    ``calls`` log lets the test assert the count was exactly zero.
    """

    def __init__(self) -> None:
        self.calls: list[tuple[tuple, dict]] = []

    def __call__(self, *args: object, **kwargs: object):  # noqa: ANN204
        self.calls.append((args, kwargs))
        raise AssertionError(
            "create_async_engine was called before configuration validation "
            "completed — fail-fast (Req 1.4) violated"
        )


@settings(max_examples=200)
@given(env=_valid_env(), dropped=st.sampled_from(_REQUIRED_VARS), mode=_drop_mode)
def test_build_registry_fails_fast_on_any_missing_variable(
    env: dict[str, str], dropped: str, mode: str
) -> None:
    """Dropping any one required var makes build_registry name it and build no engine."""
    with MonkeyPatch.context() as mp:
        # Establish a clean, fully valid environment for both prefixes.
        for var in _REQUIRED_VARS:
            mp.delenv(var, raising=False)
        for var, value in env.items():
            mp.setenv(var, value)

        # Invalidate exactly one required variable.
        if mode == "delete":
            mp.delenv(dropped, raising=False)
        elif mode == "empty":
            mp.setenv(dropped, "")
        else:  # whitespace
            mp.setenv(dropped, "   ")

        # Spy on the sole engine-construction site so we can prove none is built.
        spy = _EngineSpy()
        mp.setattr("finops_api.db.config.create_async_engine", spy)

        with pytest.raises(PersistenceConfigError) as exc_info:
            build_registry()

        # The error must name the exact variable that was removed/emptied.
        assert exc_info.value.variable_name == dropped
        assert dropped in str(exc_info.value)

        # And no engine may have been constructed before the error was raised.
        assert spy.calls == []
