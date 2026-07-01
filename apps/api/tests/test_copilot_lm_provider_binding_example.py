"""EXAMPLE test for ``LM_Backend`` provider binding and swappability.

This is a fast, network-free EXAMPLE (non-property) test for the env-driven
``LM_Backend`` configuration in :mod:`finops_api.copilot.lm_config`. It pins two
concrete behaviours of the DSPy LM abstraction:

* **Azure binding through the abstraction, transport mocked (Requirement 1.3).**
  Driven from the environment, the ``azure_openai`` provider path constructs an
  Azure-bound ``dspy.LM`` — addressed as ``azure/<deployment>`` and carrying the
  endpoint, key, and API version read verbatim from the environment — and binds
  it via ``dspy.configure`` so modules reference it only through
  ``dspy.settings.lm``. The underlying LiteLLM transport is mocked and is never
  invoked, so no real Azure OpenAI endpoint is contacted during configuration.

* **Swappability requires no definition change (Requirement 1.6).** A single
  ``dspy`` capability definition (a ``Predict`` over the
  :class:`~finops_api.copilot.signatures.CategorizeTransaction` signature) is
  constructed exactly once. The *same* module object — with its signature
  unchanged — produces its declared output fields first under a deterministic
  ``Mock_LM`` binding and then, after swapping the binding to ``azure_openai``
  (a configuration-only change with the transport mocked), under the Azure
  binding. Swapping ``mock`` → ``azure_openai`` therefore touches no signature,
  module, or capability definition.

Both behaviours run entirely in process: the ``Mock_LM`` answers from scripted
state and the Azure binding's transport is replaced with the same deterministic
responder, so no network I/O ever occurs.

_Validates: Requirements 1.3, 1.6_
"""

from __future__ import annotations

from collections.abc import Iterator
from unittest import mock

import dspy
import pytest
from dspy.utils.dummies import DummyLM

from finops_api.copilot.lm_config import (
    AZURE_OPENAI_VARS,
    COPILOT_LM_PROVIDER_ENV,
    PROVIDER_AZURE_OPENAI,
    PROVIDER_MOCK,
    LMSettings,
    build_mock_lm,
    configure_lm,
    load_lm_settings,
)
from finops_api.copilot.signatures import CategorizeTransaction

# Deterministic, test-only Azure parameters. These are *not* real credentials;
# they exist only to assert the loader carries env values verbatim into the
# constructed ``dspy.LM`` (Requirement 1.3). The endpoint never receives a call.
_AZURE_ENV = {
    "AZURE_OPENAI_ENDPOINT": "https://example-resource.openai.azure.com",
    "AZURE_OPENAI_API_KEY": "test-azure-key-not-real",
    "AZURE_OPENAI_DEPLOYMENT": "gpt-test-deployment",
    "AZURE_OPENAI_API_VERSION": "2024-02-01",
}

# A unique token embedded in the untrusted transaction text so the deterministic
# dict-of-dicts ``Mock_LM`` can match this exact request and return fixed fields.
_TXN_TOKEN = "COFFEE_TXN_42"
_SCRIPTED = {
    _TXN_TOKEN: {"suggested_account": "6000-Meals", "rationale": "beverage expense"}
}


@pytest.fixture
def _reset_dspy_lm() -> Iterator[None]:
    """Unbind any globally-configured LM after the test to avoid leakage."""
    try:
        yield
    finally:
        dspy.configure(lm=None)


def _set_azure_env(monkeypatch: pytest.MonkeyPatch) -> None:
    """Configure the environment for the ``azure_openai`` provider path."""
    monkeypatch.setenv(COPILOT_LM_PROVIDER_ENV, PROVIDER_AZURE_OPENAI)
    for name, value in _AZURE_ENV.items():
        monkeypatch.setenv(name, value)


def test_azure_openai_path_binds_azure_lm_through_abstraction_transport_mocked(
    monkeypatch: pytest.MonkeyPatch, _reset_dspy_lm: None
) -> None:
    """The ``azure_openai`` path binds an Azure ``dspy.LM`` with transport mocked (Req 1.3)."""
    _set_azure_env(monkeypatch)

    # Mock the LiteLLM transport so any real outbound call would be intercepted
    # (and asserted absent), guaranteeing no Azure endpoint is contacted.
    with mock.patch("litellm.completion") as mocked_completion:
        settings = load_lm_settings()
        assert settings.provider == PROVIDER_AZURE_OPENAI

        bound_lm = configure_lm(settings)

    # The LM was bound through DSPy's LM abstraction, not a concrete provider type.
    assert isinstance(bound_lm, dspy.LM)

    # Addressed as ``azure/<deployment>`` with env values carried verbatim.
    assert bound_lm.model == f"azure/{_AZURE_ENV['AZURE_OPENAI_DEPLOYMENT']}"
    assert bound_lm.kwargs["api_base"] == _AZURE_ENV["AZURE_OPENAI_ENDPOINT"]
    assert bound_lm.kwargs["api_key"] == _AZURE_ENV["AZURE_OPENAI_API_KEY"]
    assert bound_lm.kwargs["api_version"] == _AZURE_ENV["AZURE_OPENAI_API_VERSION"]

    # Modules see the LM only through ``dspy.settings.lm`` (the abstraction).
    assert dspy.settings.lm is bound_lm

    # Transport was mocked and never invoked: configuration contacts no endpoint.
    assert mocked_completion.call_count == 0


def test_swapping_mock_to_azure_requires_no_definition_change(
    monkeypatch: pytest.MonkeyPatch, _reset_dspy_lm: None
) -> None:
    """One module definition runs under both bindings; swapping needs no edits (Req 1.6)."""
    # The capability definition is constructed exactly once and never mutated.
    predictor = dspy.Predict(CategorizeTransaction)
    definition_id = id(predictor)
    input_fields_before = set(predictor.signature.input_fields)
    output_fields_before = set(predictor.signature.output_fields)

    inputs = {
        "grounding": "accounts: 6000-Meals",
        "transaction_text": f"{_TXN_TOKEN} amount 5.0000",
    }

    # --- Binding 1: deterministic Mock_LM (test posture) -------------------- #
    mock_lm = build_mock_lm(_SCRIPTED)
    assert dspy.settings.lm is mock_lm

    out_under_mock = predictor(**inputs)
    # Every declared output field is produced under the mock binding.
    assert out_under_mock.suggested_account == "6000-Meals"
    assert out_under_mock.rationale == "beverage expense"

    # --- Swap to the azure_openai binding (configuration-only change) ------- #
    _set_azure_env(monkeypatch)
    with mock.patch("litellm.completion") as mocked_completion:
        azure_settings = load_lm_settings()
        azure_lm = configure_lm(azure_settings)
        # Mock the Azure transport with the same deterministic responder so the
        # identical module definition can run under the Azure binding without a
        # network call. This stands in for the real LiteLLM call to Azure.
        azure_lm.forward = DummyLM(_SCRIPTED).forward

        # The SAME predictor object — no edits to its signature/definition.
        out_under_azure = predictor(**inputs)

    # The binding actually swapped from the mock to the Azure-bound dspy.LM.
    assert dspy.settings.lm is azure_lm
    assert isinstance(azure_lm, dspy.LM)
    assert azure_lm.model == f"azure/{_AZURE_ENV['AZURE_OPENAI_DEPLOYMENT']}"
    # No real Azure endpoint was contacted: the transport stayed mocked.
    assert mocked_completion.call_count == 0

    # The identical definition produced its declared outputs under both bindings.
    assert out_under_azure.suggested_account == "6000-Meals"
    assert out_under_azure.rationale == "beverage expense"

    # The module/signature definition was never changed to enable the swap.
    assert id(predictor) == definition_id
    assert set(predictor.signature.input_fields) == input_fields_before
    assert set(predictor.signature.output_fields) == output_fields_before


def test_swap_is_configuration_only_no_provider_named_in_definition() -> None:
    """A capability definition names no provider; only settings select it (Req 1.6).

    The same ``LMSettings`` abstraction expresses both providers, and the module
    definition references neither — confirming the provider is purely a
    configuration choice external to any signature/module/capability.
    """
    mock_settings = LMSettings(provider=PROVIDER_MOCK, params={})
    azure_settings = LMSettings(provider=PROVIDER_AZURE_OPENAI, params=dict(_AZURE_ENV))

    # Both providers are expressed through the one settings type.
    assert mock_settings.provider == PROVIDER_MOCK
    assert azure_settings.provider == PROVIDER_AZURE_OPENAI
    assert set(azure_settings.params) == set(AZURE_OPENAI_VARS)

    # The capability definition is provider-agnostic: nothing in the signature
    # references a concrete provider, so swapping settings needs no edit to it.
    predictor = dspy.Predict(CategorizeTransaction)
    assert "azure" not in (predictor.signature.__doc__ or "").lower()
    assert "mock" not in (predictor.signature.__doc__ or "").lower()
