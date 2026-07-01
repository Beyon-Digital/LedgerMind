"""Property-based test for module signature conformance and composition.

# Feature: ai-copilot-dspy, Property 3: Module signature conformance and composition

**Property:** For *any* DSPy module the copilot exposes — whether a prebuilt
``dspy.Predict``/``dspy.ChainOfThought`` over one of the capability signatures or
a custom ``dspy.Module`` subclass that internally composes prebuilt children —
invoking the module with a value supplied for **every** declared input field
returns an output object that carries **every** declared output field of the
module's signature (Requirements 2.3, 2.4).

This holds for the custom composed modules too: ``SuggestionModule`` (composing
``ChainOfThought``), ``ReconciliationModule`` (composing ``Predict`` over each
candidate), and ``ChatModule`` (composing ``ReAct`` with a read-only grounding
tool) each return their signature's full declared output-field set even though
they delegate to child modules.

The test is *fast* and *network-free*: a deterministic ``Mock_LM`` (DSPy's
``DummyLM``) is bound for every example and unbound afterwards
(``dspy.configure(lm=None)``). ``ChatModule`` uses ``dspy.ReAct``, whose mock is
scripted as a ``DummyLM`` **list** to drive the sequential ReAct trajectory
(a single ``finish`` step followed by the extraction turn); ``Predict`` and
``ChainOfThought`` are driven by a list whose entries supply the declared output
fields (plus ``reasoning`` for the chain-of-thought variants).

**Validates: Requirements 2.3, 2.4**
"""

from __future__ import annotations

from typing import Any

import dspy
import pytest
from dspy.utils.dummies import DummyLM
from hypothesis import given, settings
from hypothesis import strategies as st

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

# --------------------------------------------------------------------------- #
# Strategies
# --------------------------------------------------------------------------- #

# Arbitrary input-field values. Inputs are only rendered into the prompt (never
# parsed back), and the DummyLM is used in *list* mode so the scripted responses
# are independent of input content — therefore any text is a valid input value.
_input_text = st.text(min_size=1, max_size=48)

# Output-field values that the Mock_LM should return. These are formatted into
# the LM response and then parsed back by the adapter, so they are constrained
# to a parse-safe alphabet (no field-header markers / newlines).
_output_text = st.text(
    alphabet="abcdefghijklmnopqrstuvwxyz ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-",
    min_size=1,
    max_size=32,
)

# A confidence is a float output field on ScoreMatch; supply it as a numeric
# string the adapter coerces to float.
_confidence = st.floats(min_value=0.0, max_value=1.0).map(lambda v: f"{v:.4f}")


# (signature class, declared input field names, declared output field names)
_CATEGORIZE = (CategorizeTransaction, ("grounding", "transaction_text"),
               ("suggested_account", "rationale"))
_SCORE = (ScoreMatch, ("grounding", "bank_transaction", "candidate_entity"),
          ("match_confidence", "rationale"))
_ANSWER = (AnswerWithGrounding, ("grounding", "user_message"),
           ("answer", "proposed_action"))

_PREBUILT_SIGNATURES = {
    "categorize": _CATEGORIZE,
    "score": _SCORE,
    "answer": _ANSWER,
}

# Every module case the property quantifies over: three prebuilt module types
# (Predict / ChainOfThought) over each capability signature, plus the three
# custom composed modules.
_CASE_KINDS = [
    "predict:categorize",
    "predict:score",
    "predict:answer",
    "cot:categorize",
    "cot:score",
    "cot:answer",
    "custom:suggestion",
    "custom:reconciliation",
    "custom:chat",
]


def _draw_output_values(data: st.DataObject, output_fields: tuple[str, ...]) -> dict[str, Any]:
    """Draw a value for every declared output field, typed per the signature."""
    values: dict[str, Any] = {}
    for name in output_fields:
        if name == "match_confidence":
            values[name] = data.draw(_confidence)
        else:
            values[name] = data.draw(_output_text)
    return values


# --------------------------------------------------------------------------- #
# Property
# --------------------------------------------------------------------------- #
@settings(max_examples=150, deadline=None)
@given(data=st.data())
def test_module_invocation_returns_every_declared_output_field(data: st.DataObject) -> None:
    """Any prebuilt/custom module returns all declared output fields (Req 2.3, 2.4)."""
    kind = data.draw(st.sampled_from(_CASE_KINDS))

    module: dspy.Module
    call_kwargs: dict[str, Any]
    declared_outputs: tuple[str, ...]
    script: list[dict[str, Any]]

    if kind.startswith(("predict:", "cot:")):
        builder, signature_key = kind.split(":")
        signature, input_fields, declared_outputs = _PREBUILT_SIGNATURES[signature_key]

        # A value for *every* declared input field of the signature.
        call_kwargs = {name: data.draw(_input_text) for name in input_fields}
        output_values = _draw_output_values(data, declared_outputs)

        if builder == "predict":
            module = dspy.Predict(signature)
            script = [output_values]
        else:  # chain-of-thought adds a reasoning output field
            module = dspy.ChainOfThought(signature)
            script = [{"reasoning": data.draw(_output_text), **output_values}]

    elif kind == "custom:suggestion":
        module = SuggestionModule()
        declared_outputs = tuple(module.signature.output_fields.keys())
        call_kwargs = {
            "grounding": data.draw(_input_text),
            "transaction_text": data.draw(_input_text),
        }
        output_values = _draw_output_values(data, declared_outputs)
        # SuggestionModule composes ChainOfThought -> one turn with reasoning.
        script = [{"reasoning": data.draw(_output_text), **output_values}]

    elif kind == "custom:reconciliation":
        module = ReconciliationModule()
        declared_outputs = tuple(module.signature.output_fields.keys())
        candidates = data.draw(st.lists(_input_text, min_size=1, max_size=4))
        call_kwargs = {
            "grounding": data.draw(_input_text),
            "bank_transaction": data.draw(_input_text),
            "candidates": candidates,
        }
        # ReconciliationModule invokes its Predict child once per candidate.
        per_candidate = {
            "match_confidence": data.draw(_confidence),
            "rationale": data.draw(_output_text),
        }
        script = [dict(per_candidate) for _ in candidates]

    else:  # custom:chat -> ReAct, scripted as a list driving the trajectory
        module = ChatModule()
        declared_outputs = tuple(module.signature.output_fields.keys())
        call_kwargs = {
            "grounding": data.draw(_input_text),
            "user_message": data.draw(_input_text),
        }
        # First turn: ReAct decides to finish; second turn: extraction produces
        # the declared output fields (the extract step is a ChainOfThought).
        script = [
            {
                "next_thought": data.draw(_output_text),
                "next_tool_name": "finish",
                "next_tool_args": {},
            },
            {
                "reasoning": data.draw(_output_text),
                "answer": data.draw(_output_text),
                "proposed_action": data.draw(_output_text),
            },
        ]

    dspy.configure(lm=DummyLM(script))
    try:
        prediction = module(**call_kwargs)
    finally:
        # Unbind the LM after each example so no binding leaks across tests.
        dspy.configure(lm=None)

    # The invocation returns an output object carrying every declared output
    # field of the module's signature (Req 2.4) — including for the custom
    # modules that compose child modules internally (Req 2.3).
    assert declared_outputs, f"case {kind!r} has no declared output fields"
    for field_name in declared_outputs:
        assert hasattr(prediction, field_name), (
            f"module case {kind!r} omitted declared output field {field_name!r}; "
            f"present fields: {sorted(prediction.keys())}"
        )
        assert getattr(prediction, field_name) is not None, (
            f"module case {kind!r} produced a null value for declared output "
            f"field {field_name!r}"
        )


if __name__ == "__main__":  # pragma: no cover
    pytest.main([__file__, "-v"])
