"""Property-based test for environment-sourced, fail-fast LM configuration.

# Feature: ai-copilot-dspy, Property 1: Configuration is environment-sourced and fail-fast

**Property:** ``load_lm_settings(env)`` is a pure function of its environment
mapping that is *environment-sourced* and *fail-fast*:

1. For any environment map ``E`` that supplies non-empty values for every
   required variable (``COPILOT_LM_PROVIDER`` plus, for ``azure_openai``, the
   four ``AZURE_OPENAI_*`` variables), ``load_lm_settings(E)`` returns an
   ``LMSettings`` whose ``provider`` and ``params`` equal *exactly* the values
   drawn from ``E`` — no value is a hardcoded source literal (Requirement 1.2).

2. Starting from such a valid ``E``, removing or emptying any single required
   variable ``v`` makes ``load_lm_settings`` raise ``CopilotConfigError`` whose
   ``variable_name`` is *that exact variable* ``v`` (Requirement 1.5).

In both cases the configuration loader issues **no** ``LM_Backend`` request: it
is a pure read of the supplied mapping that never binds or invokes an LM. We
prove this by spying on the only LM entry points (``dspy.LM`` construction and
``dspy.configure``); their call logs must remain empty across every example.

This is a fast, pure, in-process test — no database and no network are touched.

**Validates: Requirements 1.2, 1.5**
"""

from __future__ import annotations

import string

import dspy
import pytest
from hypothesis import given, settings
from hypothesis import strategies as st
from pytest import MonkeyPatch

from finops_api.copilot.lm_config import (
    AZURE_OPENAI_VARS,
    COPILOT_LM_PROVIDER_ENV,
    PROVIDER_AZURE_OPENAI,
    PROVIDER_MOCK,
    load_lm_settings,
)
from finops_api.copilot.errors import CopilotConfigError

# The required variables when the provider is ``azure_openai``: the provider
# selector itself plus the four Azure connection variables.
_AZURE_REQUIRED_VARS = (COPILOT_LM_PROVIDER_ENV, *AZURE_OPENAI_VARS)


# --- Generators ----------------------------------------------------------------

# Non-empty, whitespace-free values. ``load_lm_settings`` treats a value as
# present when it is truthy (``if not value``); a non-empty string is always
# truthy, so these values reliably satisfy the "present" branch.
_value = st.text(
    alphabet=string.ascii_letters + string.digits + "._-:/",
    min_size=1,
    max_size=32,
)

# A single required variable is invalidated by deleting it or setting it empty.
# (Whitespace-only is intentionally excluded: the loader's ``if not value``
# check treats a non-empty whitespace string as present, matching the spec's
# "absent or empty" wording.)
_drop_mode = st.sampled_from(["delete", "empty"])


@st.composite
def _valid_azure_env(draw: st.DrawFn) -> dict[str, str]:
    """A complete, valid ``azure_openai`` environment over all required vars."""
    env: dict[str, str] = {COPILOT_LM_PROVIDER_ENV: PROVIDER_AZURE_OPENAI}
    for var in AZURE_OPENAI_VARS:
        env[var] = draw(_value)
    return env


class _LMSpy:
    """Records LM entry-point calls and refuses to perform any LM work.

    Bound over both ``dspy.LM`` (construction) and ``dspy.configure`` (binding),
    so any attempt by ``load_lm_settings`` to issue an ``LM_Backend`` request is
    recorded — the loader must never reach either site.
    """

    def __init__(self) -> None:
        self.calls: list[tuple[tuple, dict]] = []

    def __call__(self, *args: object, **kwargs: object):  # noqa: ANN204
        self.calls.append((args, kwargs))
        raise AssertionError(
            "load_lm_settings issued an LM_Backend request (dspy.LM/configure) "
            "— it must be a pure, fail-fast read of the environment (Req 1.2, 1.5)"
        )


def _install_lm_spy(mp: MonkeyPatch) -> _LMSpy:
    """Replace every LM entry point with a single shared spy."""
    spy = _LMSpy()
    mp.setattr(dspy, "LM", spy)
    mp.setattr(dspy, "configure", spy)
    return spy


# --- Property 1a: environment-sourced (exact round-trip, no literals) ----------


@settings(max_examples=200)
@given(env=_valid_azure_env())
def test_load_lm_settings_returns_exact_environment_values(env: dict[str, str]) -> None:
    """Returned settings equal exactly the supplied env values (Req 1.2)."""
    with MonkeyPatch.context() as mp:
        spy = _install_lm_spy(mp)

        settings_obj = load_lm_settings(env)

        # The provider equals exactly the supplied selector value.
        assert settings_obj.provider == PROVIDER_AZURE_OPENAI
        # Every Azure parameter equals exactly the value drawn from the env —
        # proving the values are sourced from the environment, not literals.
        assert dict(settings_obj.params) == {var: env[var] for var in AZURE_OPENAI_VARS}
        # No LM request was issued while loading configuration.
        assert spy.calls == []


@settings(max_examples=100)
@given(data=st.data())
def test_load_lm_settings_mock_provider_has_no_params(data: st.DataObject) -> None:
    """The ``mock`` provider round-trips with no parameters and no LM request."""
    # Extra unrelated env entries must not leak into the resolved settings.
    extra_key = data.draw(_value)
    extra_val = data.draw(_value)
    env = {COPILOT_LM_PROVIDER_ENV: PROVIDER_MOCK, extra_key: extra_val}

    with MonkeyPatch.context() as mp:
        spy = _install_lm_spy(mp)

        settings_obj = load_lm_settings(env)

        assert settings_obj.provider == PROVIDER_MOCK
        assert dict(settings_obj.params) == {}
        assert spy.calls == []


# --- Property 1b: fail-fast on any single missing/empty required variable ------


@settings(max_examples=200)
@given(
    env=_valid_azure_env(),
    dropped=st.sampled_from(_AZURE_REQUIRED_VARS),
    mode=_drop_mode,
)
def test_load_lm_settings_fails_fast_naming_missing_variable(
    env: dict[str, str], dropped: str, mode: str
) -> None:
    """Dropping any one required var raises naming it, issuing no LM request (Req 1.5)."""
    # Invalidate exactly one required variable.
    if mode == "delete":
        env.pop(dropped, None)
    else:  # empty
        env[dropped] = ""

    with MonkeyPatch.context() as mp:
        spy = _install_lm_spy(mp)

        with pytest.raises(CopilotConfigError) as exc_info:
            load_lm_settings(env)

        # The error names the exact variable that was removed/emptied.
        assert exc_info.value.variable_name == dropped
        assert dropped in str(exc_info.value)

        # No LM_Backend request was issued on the fail-fast path.
        assert spy.calls == []
