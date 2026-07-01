"""EXAMPLE test for the AI Copilot evaluation harness.

This is a fast, network-free EXAMPLE (non-property) test pinning the concrete
contract of the evaluation harness in :mod:`finops_api.copilot.eval_harness`. It
exercises the behaviour the design promises for the harness (``design.md``
module layout: ``eval_harness.py``) and Requirement 15.4:

* The harness runs a real ``Copilot_Capability`` — the
  :class:`~finops_api.copilot.modules.SuggestionModule` — over a **fixed list of
  labeled examples** under a deterministic, network-free ``Mock_LM`` scripted
  through :func:`~finops_api.copilot.eval_harness.evaluate`'s ``scripted``
  argument.

* It reports **produced-vs-expected comparisons**: both a *matched* example
  (whose ``expected`` equals the module's deterministic output) and a
  *mismatched* example (whose ``expected`` differs) are represented, with the
  per-field match booleans and per-example ``matched`` flag set accordingly.

* The aggregate ``passed``/``total`` counts (and the derived ``all_passed`` /
  ``pass_rate`` / ``summary``) reflect exactly one matched of two examples.

* Running ``evaluate`` twice over the same examples and the same ``Mock_LM``
  script yields **equal reports** — the harness is deterministic.

* ``require_mock_lm`` fails closed: with no scripted mapping and no ``Mock_LM``
  bound, ``evaluate`` raises :class:`~finops_api.copilot.errors.CopilotConfigError`
  rather than risk contacting an external endpoint.

The LM binding is always unbound afterward (``dspy.configure(lm=None)``) so no
global state leaks across tests.

_Validates: Requirements 15.4_
"""

from __future__ import annotations

from collections.abc import Iterator

import dspy
import pytest

from finops_api.copilot.errors import CopilotConfigError
from finops_api.copilot.eval_harness import EvalReport, LabeledExample, evaluate
from finops_api.copilot.modules import SuggestionModule

# A fixed marker the labeled examples always embed in the grounding string. The
# deterministic dict-of-dicts Mock_LM is keyed on this marker so it matches the
# rendered prompt of every example, yielding fixed scripted output fields
# independent of the surrounding per-example text.
_GROUNDING_MARKER = "EVAL_HARNESS_MARKER_42"

# The deterministic output the scripted Mock_LM produces for every example.
# ``reasoning`` is the extra field the ChainOfThought child emits.
_SCRIPTED_OUTPUT = {
    "reasoning": "A coffee purchase is categorized as a meals expense.",
    "suggested_account": "6000-Meals",
    "rationale": "Beverage expense mapped to meals.",
}
_SCRIPT = {_GROUNDING_MARKER: dict(_SCRIPTED_OUTPUT)}


@pytest.fixture(autouse=True)
def _unbind_lm() -> Iterator[None]:
    """Unbind any globally-configured LM after each test to avoid leakage."""
    try:
        yield
    finally:
        dspy.configure(lm=None)


def _fixed_examples() -> list[LabeledExample]:
    """A fixed labeled set: one matched and one mismatched example.

    Both examples drive the module to the same deterministic scripted output
    (the marker is present in each grounding string). The first example's
    ``expected`` equals that output (a match); the second's ``suggested_account``
    differs (a mismatch on that field, while ``rationale`` still matches).
    """
    return [
        LabeledExample(
            name="coffee-matches",
            inputs={
                "grounding": f"{_GROUNDING_MARKER} accounts: 6000-Meals",
                "transaction_text": "Coffee shop purchase 5.0000",
            },
            expected={
                "suggested_account": "6000-Meals",
                "rationale": "Beverage expense mapped to meals.",
            },
        ),
        LabeledExample(
            name="coffee-mismatches",
            inputs={
                "grounding": f"{_GROUNDING_MARKER} accounts: 6000-Meals",
                "transaction_text": "Coffee shop purchase 5.0000",
            },
            expected={
                "suggested_account": "9999-Wrong-Account",
                "rationale": "Beverage expense mapped to meals.",
            },
        ),
    ]


def test_harness_reports_produced_vs_expected_comparisons() -> None:
    """The harness compares produced vs expected per example and field (Req 15.4)."""
    report = evaluate(SuggestionModule(), _fixed_examples(), scripted=dict(_SCRIPT))

    # Both examples are represented, in input order.
    assert isinstance(report, EvalReport)
    assert report.total == 2
    assert [result.name for result in report.results] == [
        "coffee-matches",
        "coffee-mismatches",
    ]

    matched_result, mismatched_result = report.results

    # The matched example: every compared field equals the scripted output.
    assert matched_result.matched is True
    assert matched_result.field_matches == {
        "suggested_account": True,
        "rationale": True,
    }
    assert matched_result.produced == {
        "suggested_account": "6000-Meals",
        "rationale": "Beverage expense mapped to meals.",
    }

    # The mismatched example: the account field differs, rationale still matches.
    assert mismatched_result.matched is False
    assert mismatched_result.field_matches == {
        "suggested_account": False,
        "rationale": True,
    }
    # The produced value is the (correct) scripted output, not the wrong expected.
    assert mismatched_result.produced["suggested_account"] == "6000-Meals"
    assert mismatched_result.expected["suggested_account"] == "9999-Wrong-Account"


def test_harness_aggregate_counts_are_correct() -> None:
    """Aggregate passed/total and derived metrics reflect one of two matched (Req 15.4)."""
    report = evaluate(SuggestionModule(), _fixed_examples(), scripted=dict(_SCRIPT))

    assert report.passed == 1
    assert report.total == 2
    assert report.all_passed is False
    assert report.pass_rate == pytest.approx(0.5)
    assert report.summary() == "1/2 examples matched"


def test_harness_is_deterministic_across_runs() -> None:
    """Running evaluate twice over the same set and script yields equal reports (Req 15.4)."""
    examples = _fixed_examples()

    first = evaluate(SuggestionModule(), examples, scripted=dict(_SCRIPT))
    second = evaluate(SuggestionModule(), examples, scripted=dict(_SCRIPT))

    # The EvalReport (and its nested per-example results) compare equal.
    assert first == second
    assert first.results == second.results
    assert (first.passed, first.total) == (second.passed, second.total)


def test_harness_all_passed_when_every_example_matches() -> None:
    """A fixed set whose expectations all match the scripted output fully passes (Req 15.4)."""
    all_matching = [
        LabeledExample(
            name="match-only",
            inputs={
                "grounding": f"{_GROUNDING_MARKER} accounts: 6000-Meals",
                "transaction_text": "Coffee shop purchase 5.0000",
            },
            expected={
                "suggested_account": "6000-Meals",
                "rationale": "Beverage expense mapped to meals.",
            },
        ),
    ]

    report = evaluate(SuggestionModule(), all_matching, scripted=dict(_SCRIPT))

    assert report.passed == report.total == 1
    assert report.all_passed is True
    assert report.pass_rate == pytest.approx(1.0)


def test_harness_fails_closed_without_a_bound_mock_lm() -> None:
    """require_mock_lm refuses to run when no Mock_LM is bound (no scripted, no binding)."""
    # Ensure no LM is bound so the harness cannot guarantee an offline run.
    dspy.configure(lm=None)

    with pytest.raises(CopilotConfigError):
        evaluate(
            SuggestionModule(),
            _fixed_examples(),
            require_mock_lm=True,
        )
