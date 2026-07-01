"""``LM_Backend`` configuration for the AI Copilot (DSPy) subsystem.

This module is the **sole** place the DSPy language model is bound. It reads the
provider and connection parameters from environment variables, binds Azure
OpenAI in deployed environments through DSPy's LM abstraction, binds a
deterministic, network-free :class:`MockLM` under test, fails fast on missing
configuration, and never logs or ``repr``s a credential value.

Design posture (see ``design.md`` Component 1):

* The provider is selected by the ``COPILOT_LM_PROVIDER`` environment variable
  (``"azure_openai"`` | ``"mock"``).
* For ``azure_openai`` the four ``AZURE_OPENAI_*`` variables are read verbatim
  from the environment; **no credential literal appears in this source**
  (Requirement 1.2).
* Any absent/empty required variable raises
  :class:`~finops_api.copilot.errors.CopilotConfigError` naming that exact
  variable *before* any LM request is issued (Requirements 1.5, 12.1).
* The LM is exposed only through ``dspy.configure``/``dspy.settings.lm`` so
  modules reference it abstractly and swapping ``mock`` for ``azure_openai``
  requires no change to any signature, module, or capability (Requirement 1.6).
* :class:`LMSettings` is frozen and its ``__repr__`` excludes every ``params``
  value so credentials never leak to logs, traces, or records (Requirement
  12.1).
"""

from __future__ import annotations

import os
from collections.abc import Mapping
from dataclasses import dataclass, field
from typing import Any

import dspy

from .errors import CopilotConfigError

__all__ = [
    "COPILOT_LM_PROVIDER_ENV",
    "AZURE_OPENAI_VARS",
    "PROVIDER_AZURE_OPENAI",
    "PROVIDER_MOCK",
    "LMSettings",
    "MockLM",
    "load_lm_settings",
    "configure_lm",
    "build_mock_lm",
]

# Name of the environment variable selecting the LM provider.
COPILOT_LM_PROVIDER_ENV = "COPILOT_LM_PROVIDER"

# The required Azure OpenAI connection variables, read verbatim from the
# environment. These are variable *names* only — no credential value lives in
# this source (Requirement 1.2).
AZURE_OPENAI_VARS = (
    "AZURE_OPENAI_ENDPOINT",
    "AZURE_OPENAI_API_KEY",
    "AZURE_OPENAI_DEPLOYMENT",
    "AZURE_OPENAI_API_VERSION",
)

PROVIDER_AZURE_OPENAI = "azure_openai"
PROVIDER_MOCK = "mock"


@dataclass(frozen=True)
class LMSettings:
    """An immutable snapshot of the resolved ``LM_Backend`` configuration.

    ``params`` carries the provider's connection parameters (for
    ``azure_openai`` the endpoint, API key, deployment, and API version). Every
    value is treated as secret: :meth:`__repr__` renders only the provider and
    the parameter *names*, never their values, so a credential can never reach a
    log, trace, or persisted record through an accidental ``repr`` (Requirement
    12.1).

    Attributes:
        provider: The selected provider (``"azure_openai"`` | ``"mock"``).
        params: The provider connection parameters keyed by environment
            variable name. Values are credentials and are never rendered.
    """

    provider: str
    params: Mapping[str, str] = field(default_factory=dict)

    def __repr__(self) -> str:  # pragma: no cover - exercised via tests
        # Render parameter *names* only; values are credentials and must never
        # appear in a repr/log/trace (Requirement 12.1).
        param_names = sorted(self.params.keys())
        return f"LMSettings(provider={self.provider!r}, params_keys={param_names!r})"

    # Reuse the credential-safe representation for ``str`` as well so f-strings
    # and ``print`` never leak a value either.
    __str__ = __repr__


class MockLM(dspy.utils.dummies.DummyLM):
    """A deterministic, network-free ``LM_Backend`` for tests.

    Wraps DSPy's built-in ``DummyLM`` so that:

    * no external model endpoint is ever contacted (Requirement 1.4), and
    * given a fixed configuration and fixed inputs, repeated invocations return
      identical outputs (Requirement 2.5 / deterministic test posture).

    ``scripted`` maps a substring that may appear in the final prompt message to
    the output field dictionary the model should return for it (DSPy
    dict-of-dicts mode). When ``scripted`` is ``None`` the model is still fully
    deterministic, returning a constant placeholder for every request.
    """

    def __init__(self, scripted: Mapping[str, Any] | None = None) -> None:
        # DummyLM accepts a dict-of-dicts; an empty mapping yields a constant,
        # deterministic placeholder response for any prompt.
        super().__init__(dict(scripted) if scripted is not None else {})


def load_lm_settings(env: Mapping[str, str] | None = None) -> LMSettings:
    """Resolve :class:`LMSettings` from the environment, failing fast.

    Reads ``COPILOT_LM_PROVIDER`` and, for ``azure_openai``, the four
    ``AZURE_OPENAI_*`` variables verbatim. The first absent or empty required
    variable raises :class:`CopilotConfigError` naming that exact variable, and
    no ``LM_Backend`` request is issued (Requirements 1.2, 1.5, 12.1).

    Args:
        env: The environment mapping to read; defaults to :data:`os.environ`.
            Supplying an explicit mapping makes the loader pure and testable.

    Returns:
        The resolved settings whose fields equal exactly the environment values
        with no source literal substituted in.

    Raises:
        CopilotConfigError: If a required variable is missing/empty, or the
            provider value is unrecognized.
    """
    source: Mapping[str, str] = os.environ if env is None else env

    provider = source.get(COPILOT_LM_PROVIDER_ENV, "")
    if not provider:
        raise CopilotConfigError(COPILOT_LM_PROVIDER_ENV)

    if provider == PROVIDER_AZURE_OPENAI:
        params: dict[str, str] = {}
        for variable_name in AZURE_OPENAI_VARS:
            value = source.get(variable_name, "")
            if not value:
                raise CopilotConfigError(variable_name)
            params[variable_name] = value
        return LMSettings(provider=PROVIDER_AZURE_OPENAI, params=params)

    if provider == PROVIDER_MOCK:
        return LMSettings(provider=PROVIDER_MOCK, params={})

    # Unrecognized provider: treat the provider variable itself as the offender.
    raise CopilotConfigError(COPILOT_LM_PROVIDER_ENV)


def configure_lm(settings: LMSettings | None = None) -> dspy.LM:
    """Bind the DSPy ``LM_Backend`` from ``settings`` and return it.

    For ``azure_openai`` this binds ``dspy.LM`` to the Azure OpenAI endpoint
    through the DSPy/LiteLLM abstraction (Requirement 1.3). For ``mock`` this
    binds a deterministic :class:`MockLM` that contacts no endpoint
    (Requirement 1.4). In both cases the LM is installed via
    ``dspy.configure(lm=...)`` so modules reference it only through
    ``dspy.settings.lm`` (Requirement 1.6).

    Args:
        settings: The resolved settings; when ``None`` they are loaded from the
            environment via :func:`load_lm_settings`.

    Returns:
        The bound ``dspy.LM`` instance (also installed on ``dspy.settings``).

    Raises:
        CopilotConfigError: If configuration is missing/empty or the provider is
            unrecognized.
    """
    settings = settings if settings is not None else load_lm_settings()

    if settings.provider == PROVIDER_MOCK:
        return build_mock_lm()

    if settings.provider == PROVIDER_AZURE_OPENAI:
        params = settings.params
        # LiteLLM addresses Azure OpenAI deployments as ``azure/<deployment>``.
        lm = dspy.LM(
            model=f"azure/{params['AZURE_OPENAI_DEPLOYMENT']}",
            api_base=params["AZURE_OPENAI_ENDPOINT"],
            api_key=params["AZURE_OPENAI_API_KEY"],
            api_version=params["AZURE_OPENAI_API_VERSION"],
        )
        dspy.configure(lm=lm)
        return lm

    # Defensive: settings produced by load_lm_settings can only be one of the
    # known providers, but guard against direct construction with a bad value.
    raise CopilotConfigError(COPILOT_LM_PROVIDER_ENV)


def build_mock_lm(scripted: Mapping[str, Any] | None = None) -> MockLM:
    """Build a deterministic, network-free :class:`MockLM` and bind it.

    Installs the mock via ``dspy.configure(lm=...)`` so capability modules,
    which reference the LM only through ``dspy.settings.lm``, run with no
    external model call (Requirements 1.4, 1.6).

    Args:
        scripted: Optional mapping from a prompt substring to the output field
            dictionary the model should return for it. When omitted the mock is
            still deterministic, returning a constant placeholder.

    Returns:
        The bound :class:`MockLM` instance.
    """
    mock_lm = MockLM(scripted)
    dspy.configure(lm=mock_lm)
    return mock_lm
