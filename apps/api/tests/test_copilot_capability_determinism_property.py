"""Property test for deterministic, network-free capability execution.

# Feature: ai-copilot-dspy, Property 2: Capabilities complete deterministically under a Mock_LM with no external call

This is a fast, in-process property test (Hypothesis, >=100 iterations) covering
the design's **Property 2**. For any capability module executed with a fixed
grounding string and fixed request input under a deterministic ``Mock_LM``:

* the call completes **without contacting any external model endpoint**, and
* two executions with identical inputs produce **identical advisory outputs**
  (the same values for every declared output field).

How each invariant is established:

* **No external call (Requirements 1.4, 15.1).** The whole execution runs under
  ``mock.patch("litellm.completion")``. DSPy/LiteLLM is the only transport a
  real ``LM_Backend`` would use to reach an endpoint, so asserting the patched
  transport's ``call_count == 0`` proves no external endpoint was contacted. We
  additionally assert the bound LM is the in-process
  :class:`~finops_api.copilot.lm_config.MockLM` (reached via ``dspy.settings.lm``),
  confirming capabilities reference the ``LM_Backend`` only through the DSPy
  abstraction (Requirement 1.6) and that the bound LM is network-free.

* **Determinism (Requirements 2.5, 15.2).** Each capability is executed twice.
  Before each execution a *fresh, identically-scripted* ``Mock_LM`` is bound via
  :func:`~finops_api.copilot.lm_config.build_mock_lm`, so both runs see an
  identical fixed configuration and identical fixed inputs. Because the
  ``Mock_LM`` is deterministic, the declared output field values of the two runs
  must be equal. (A fresh binding per run is required for the ``ReAct``-based
  chat capability, whose multi-step trajectory consumes the scripted LM; binding
  an identically-scripted LM keeps the configuration fixed across both runs.)

The deterministic ``Mock_LM`` is scripted in DSPy *dict-of-dicts* mode keyed on
a fixed marker token (:data:`_GROUNDING_MARKER`) that the strategies always
embed in the grounding string. Because that marker appears in every rendered
prompt for the example, the mock returns the same scripted output fields for
every internal LM call (including each candidate scored by the reconciliation
module and both the action-selection and answer-extraction calls of the
``ReAct`` chat module), making the advisory output a deterministic function of
the fixed inputs regardless of the surrounding generated text.

The LM is unbound (``dspy.configure(lm=None)``) after every test by the
``_unbind_lm`` fixture so no global binding leaks between tests.

_Validates: Requirements 1.4, 2.5, 15.1, 15.2_
"""

from __future__ import annotations

from collections.abc import Iterator
from typing import Any
from unittest import mock

import dspy
import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.copilot.lm_config import MockLM, build_mock_lm
from finops_api.copilot.modules import (
    ChatModule,
    ReconciliationModule,
    SuggestionModule,
)

# A fixed marker the strategies always embed in the grounding string. The
# deterministic dict-of-dicts Mock_LM is keyed on this marker so it matches the
# rendered prompt of every internal LM call for an example, yielding fixed
# scripted output fields independent of the surrounding generated text.
_GROUNDING_MARKER = "GROUNDING_MARKER_7Q"

# >=100 iterations as required by the property; deadline disabled because module
# construction (especially ReAct) is comparatively heavy per example.
_PBT_SETTINGS = settings(max_examples=100, deadline=None)


@pytest.fixture(autouse=True)
def _unbind_lm() -> Iterator[None]:
    """Unbind any globally-configured LM after each test to avoid leakage."""
    try:
        yield
    finally:
        dspy.configure(lm=None)


# --------------------------------------------------------------------------- #
# Strategies — fixed grounding + request inputs per example
# --------------------------------------------------------------------------- #
# Free text that may include adversarial-looking instructions; treated purely as
# data by the modules. We keep it printable and bounded for fast iteration.
_free_text = st.text(
    alphabet=st.characters(min_codepoint=32, max_codepoint=126),
    min_size=0,
    max_size=80,
)


@st.composite
def _grounding(draw: st.DrawFn) -> str:
    """A grounding string that always carries the fixed marker token."""
    body = draw(_free_text)
    return f"{_GROUNDING_MARKER} {body}"


# Candidate system-entity descriptions for the reconciliation capability; at
# least one candidate so a match is always selected.
_candidates = st.lists(_free_text, min_size=1, max_size=4)


def _assert_no_external_call(mocked_completion: mock.MagicMock) -> None:
    """Assert the run was network-free and bound to the in-process Mock_LM."""
    # The LiteLLM transport — the only path to a real endpoint — was never used.
    assert mocked_completion.call_count == 0
    # Capabilities reach the LM only through the DSPy abstraction, and the bound
    # LM is the deterministic, network-free Mock_LM.
    assert isinstance(dspy.settings.lm, MockLM)


# --------------------------------------------------------------------------- #
# Property 2 — Suggestion capability (ChainOfThought)
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(grounding=_grounding(), transaction_text=_free_text)
def test_suggestion_capability_is_deterministic_and_network_free(
    grounding: str, transaction_text: str
) -> None:
    """SuggestionModule completes offline and is deterministic (Req 1.4, 2.5, 15.1, 15.2)."""
    script: dict[str, dict[str, Any]] = {
        _GROUNDING_MARKER: {
            "reasoning": "deterministic rationale",
            "suggested_account": "6000-Meals",
            "rationale": "scripted advisory rationale",
        }
    }
    output_fields = ("suggested_account", "rationale")

    def run_once() -> dict[str, Any]:
        build_mock_lm(dict(script))  # fresh, identically-scripted Mock_LM
        prediction = SuggestionModule()(
            grounding=grounding, transaction_text=transaction_text
        )
        return {field: getattr(prediction, field) for field in output_fields}

    with mock.patch("litellm.completion") as mocked_completion:
        first = run_once()
        second = run_once()
        _assert_no_external_call(mocked_completion)

    # Two executions with identical fixed inputs produce identical advisory output.
    assert first == second


# --------------------------------------------------------------------------- #
# Property 2 — Reconciliation capability (Predict, ranked over candidates)
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(
    grounding=_grounding(),
    bank_transaction=_free_text,
    candidates=_candidates,
)
def test_reconciliation_capability_is_deterministic_and_network_free(
    grounding: str, bank_transaction: str, candidates: list[str]
) -> None:
    """ReconciliationModule completes offline and is deterministic (Req 1.4, 2.5, 15.1, 15.2)."""
    script: dict[str, dict[str, Any]] = {
        _GROUNDING_MARKER: {
            "match_confidence": "0.8",
            "rationale": "scripted match rationale",
        }
    }
    output_fields = ("match_confidence", "rationale", "matched_candidate")

    def run_once() -> dict[str, Any]:
        build_mock_lm(dict(script))  # fresh, identically-scripted Mock_LM
        prediction = ReconciliationModule()(
            grounding=grounding,
            bank_transaction=bank_transaction,
            candidates=list(candidates),
        )
        return {field: getattr(prediction, field) for field in output_fields}

    with mock.patch("litellm.completion") as mocked_completion:
        first = run_once()
        second = run_once()
        _assert_no_external_call(mocked_completion)

    assert first == second


# --------------------------------------------------------------------------- #
# Property 2 — Chat capability (ReAct, multi-step trajectory)
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(grounding=_grounding(), user_message=_free_text)
def test_chat_capability_is_deterministic_and_network_free(
    grounding: str, user_message: str
) -> None:
    """ChatModule (ReAct) completes offline and is deterministic (Req 1.4, 2.5, 15.1, 15.2)."""
    # A single scripted value carrying every field both the ReAct action-selection
    # step (next_thought/next_tool_name/next_tool_args) and the answer-extraction
    # step (answer/proposed_action) need. ``finish`` terminates the trajectory in
    # one step so the run completes deterministically.
    script: dict[str, dict[str, Any]] = {
        _GROUNDING_MARKER: {
            "next_thought": "I can answer directly from the grounding.",
            "next_tool_name": "finish",
            "next_tool_args": {},
            "reasoning": "deterministic reasoning",
            "answer": "Scripted advisory answer.",
            "proposed_action": "NONE",
        }
    }
    output_fields = ("answer", "proposed_action")

    def run_once() -> dict[str, Any]:
        build_mock_lm(dict(script))  # fresh, identically-scripted Mock_LM
        prediction = ChatModule()(grounding=grounding, user_message=user_message)
        return {field: getattr(prediction, field) for field in output_fields}

    with mock.patch("litellm.completion") as mocked_completion:
        first = run_once()
        second = run_once()
        _assert_no_external_call(mocked_completion)

    assert first == second
