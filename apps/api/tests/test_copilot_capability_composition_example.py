"""EXAMPLE test for AI Copilot capability composition.

This is a fast, network-free EXAMPLE (non-property) test pinning the concrete
composition contract of the four advisory capability modules in
:mod:`finops_api.copilot.modules`. It asserts, with worked examples, the four
behaviours the design's Component 3 promises:

* **Each capability exposes modules with declared signatures (Requirement 1.1).**
  Every capability module exposes a :class:`dspy.Signature` via its
  :attr:`signature` attribute, and that signature declares both typed *input*
  and typed *output* fields — the I/O contract the step consumes and produces.

* **Prebuilt ``Predict``/``ChainOfThought``/``ReAct`` are constructible
  (Requirement 2.1).** The prebuilt DSPy module types the capabilities are built
  from can be constructed directly over the copilot's signatures, confirming the
  engine composes from the prebuilt catalogue.

* **A custom ``dspy.Module`` subclass composes a prebuilt child (Requirement
  2.2).** Each capability module is a ``dspy.Module`` subclass whose composed
  child attribute is an instance of the expected prebuilt type
  (``ChainOfThought`` for suggestions, ``Predict`` for reconciliation, ``ReAct``
  for chat).

* **A single module is invocable in isolation under a ``Mock_LM`` (Requirement
  15.3).** Each module, invoked on its own with a deterministic ``Mock_LM``
  bound through ``dspy.settings.lm``, returns an output object carrying every
  output field its declared signature promises — with no external endpoint
  contacted.

All four custom modules are exercised in process: the ``Mock_LM`` answers from
scripted state (a dict-of-dicts for the ``Predict``/``ChainOfThought`` modules,
a list-scripted trajectory for the ``ReAct`` chat module) and the LM binding is
always unbound afterward so no state leaks across tests.

_Validates: Requirements 1.1, 2.1, 2.2, 15.3_
"""

from __future__ import annotations

from collections.abc import Iterator

import dspy
import pytest
from dspy.utils.dummies import DummyLM

from finops_api.copilot.lm_config import build_mock_lm
from finops_api.copilot.modules import (
    ChatModule,
    ReconciliationModule,
    SuggestionModule,
)
from finops_api.copilot.signatures import (
    AnswerWithGrounding,
    CategorizeTransaction,
    ScoreMatch,
)


@pytest.fixture
def _reset_dspy_lm() -> Iterator[None]:
    """Unbind any globally-configured LM after the test to avoid leakage."""
    try:
        yield
    finally:
        dspy.configure(lm=None)


# --------------------------------------------------------------------------- #
# Requirement 1.1 — each capability exposes a declared signature with I/O fields
# --------------------------------------------------------------------------- #
def test_each_capability_module_exposes_declared_signature_with_io_fields() -> None:
    """Each capability module exposes a signature with input + output fields (Req 1.1)."""
    cases = [
        (SuggestionModule, CategorizeTransaction, {"grounding", "transaction_text"},
         {"suggested_account", "rationale"}),
        (ReconciliationModule, ScoreMatch,
         {"grounding", "bank_transaction", "candidate_entity"},
         {"match_confidence", "rationale"}),
        (ChatModule, AnswerWithGrounding, {"grounding", "user_message"},
         {"answer", "proposed_action"}),
    ]

    for module_cls, expected_sig, expected_inputs, expected_outputs in cases:
        # The module declares its DSPy_Signature (the I/O contract).
        assert module_cls.signature is expected_sig
        assert issubclass(module_cls.signature, dspy.Signature)

        # The signature declares both typed input and typed output fields.
        input_fields = set(module_cls.signature.input_fields)
        output_fields = set(module_cls.signature.output_fields)
        assert input_fields == expected_inputs
        assert output_fields == expected_outputs
        # A declared signature must carry at least one input AND one output.
        assert input_fields and output_fields


# --------------------------------------------------------------------------- #
# Requirement 2.1 — prebuilt Predict/ChainOfThought/ReAct are constructible
# --------------------------------------------------------------------------- #
def test_prebuilt_modules_are_constructible_over_signatures() -> None:
    """Prebuilt ``Predict``/``ChainOfThought``/``ReAct`` construct over signatures (Req 2.1)."""
    predict = dspy.Predict(ScoreMatch)
    chain_of_thought = dspy.ChainOfThought(CategorizeTransaction)
    react = dspy.ReAct(AnswerWithGrounding, tools=[])

    assert isinstance(predict, dspy.Predict)
    assert isinstance(chain_of_thought, dspy.ChainOfThought)
    assert isinstance(react, dspy.ReAct)

    # Each prebuilt module is itself a composable ``dspy.Module``.
    for prebuilt in (predict, chain_of_thought, react):
        assert isinstance(prebuilt, dspy.Module)


# --------------------------------------------------------------------------- #
# Requirement 2.2 — custom dspy.Module subclasses compose the expected children
# --------------------------------------------------------------------------- #
def test_custom_modules_subclass_dspy_module_and_compose_prebuilt_children() -> None:
    """Each custom module subclasses ``dspy.Module`` and composes a prebuilt child (Req 2.2)."""
    # SuggestionModule composes a ChainOfThought child.
    suggestion = SuggestionModule()
    assert isinstance(suggestion, dspy.Module)
    assert isinstance(suggestion.categorize, dspy.ChainOfThought)

    # ReconciliationModule composes a Predict child.
    reconciliation = ReconciliationModule()
    assert isinstance(reconciliation, dspy.Module)
    assert isinstance(reconciliation.score, dspy.Predict)

    # ChatModule composes a ReAct child.
    chat = ChatModule()
    assert isinstance(chat, dspy.Module)
    assert isinstance(chat.answer, dspy.ReAct)


# --------------------------------------------------------------------------- #
# Requirement 15.3 — a single module is invocable in isolation under a Mock_LM
# --------------------------------------------------------------------------- #
def test_suggestion_module_invocable_in_isolation_under_mock_lm(
    _reset_dspy_lm: None,
) -> None:
    """SuggestionModule runs in isolation under a Mock_LM, returning all outputs (Req 15.3)."""
    # Deterministic Mock_LM keyed on a token present in the untrusted text. The
    # ChainOfThought child also produces a ``reasoning`` field.
    mock_lm = build_mock_lm(
        {
            "COFFEE_TXN_7": {
                "reasoning": "A coffee purchase is a meals expense.",
                "suggested_account": "6000-Meals",
                "rationale": "Beverage expense mapped to meals.",
            }
        }
    )
    assert dspy.settings.lm is mock_lm

    out = SuggestionModule()(
        grounding="accounts: 6000-Meals",
        transaction_text="COFFEE_TXN_7 amount 5.0000",
    )

    # The output object carries every declared output field of the signature.
    assert out.suggested_account == "6000-Meals"
    assert out.rationale == "Beverage expense mapped to meals."


def test_reconciliation_module_invocable_in_isolation_under_mock_lm(
    _reset_dspy_lm: None,
) -> None:
    """ReconciliationModule runs in isolation under a Mock_LM, returning all outputs (Req 15.3)."""
    # One scripted response per candidate scored by the Predict child; the module
    # ranks them and returns the highest-confidence match.
    mock_lm = build_mock_lm(
        {
            "INV-100": {"match_confidence": "0.95", "rationale": "amounts and date match"},
            "INV-200": {"match_confidence": "0.10", "rationale": "no correlation"},
        }
    )
    assert dspy.settings.lm is mock_lm

    out = ReconciliationModule()(
        grounding="entries: INV-100, INV-200",
        bank_transaction="ACH credit 1200.0000",
        candidates=["INV-100", "INV-200"],
    )

    # Every declared output field of ScoreMatch is present on the prediction,
    # plus the chosen candidate, which is the highest-confidence match.
    assert float(out.match_confidence) == pytest.approx(0.95)
    assert out.rationale == "amounts and date match"
    assert out.matched_candidate == "INV-100"


def test_chat_module_invocable_in_isolation_under_mock_lm(
    _reset_dspy_lm: None,
) -> None:
    """ChatModule (ReAct) runs in isolation under a list-scripted Mock_LM (Req 15.3)."""
    # ReAct needs a list-scripted trajectory: the first step finishes the
    # reasoning loop, the second (the ChainOfThought extraction) yields the
    # declared output fields plus its own ``reasoning``.
    trajectory = [
        {
            "next_thought": "The cash balance is available in the grounding snapshot.",
            "next_tool_name": "finish",
            "next_tool_args": {},
        },
        {
            "reasoning": "Grounding reports the 1000-Cash balance directly.",
            "answer": "Your 1000-Cash balance is 1200.0000.",
            "proposed_action": "NONE",
        },
    ]
    # The ReAct trajectory is list-scripted, so bind a DummyLM directly.
    dspy.configure(lm=DummyLM(trajectory))

    out = ChatModule()(
        grounding="accounts: 1000-Cash balance 1200.0000",
        user_message="What is my cash balance?",
    )

    # The output object carries every declared output field of AnswerWithGrounding.
    assert out.answer == "Your 1000-Cash balance is 1200.0000."
    assert out.proposed_action == "NONE"
