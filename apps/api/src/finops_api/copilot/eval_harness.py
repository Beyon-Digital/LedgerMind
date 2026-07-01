"""Deterministic, network-free evaluation harness for Copilot capabilities.

This module realizes the design's evaluation harness (``design.md`` module
layout: ``eval_harness.py`` — "labeled-example evaluation over a capability with
Mock_LM"). It runs a single ``Copilot_Capability`` — realized by any
:class:`dspy.Module` from :mod:`finops_api.copilot.modules`
(:class:`~finops_api.copilot.modules.SuggestionModule`,
:class:`~finops_api.copilot.modules.ReconciliationModule`,
:class:`~finops_api.copilot.modules.ChatModule`) — over a **fixed list of
labeled examples** under a deterministic ``Mock_LM`` and reports a comparison of
the produced output fields against the expected output fields (Requirement
15.4).

Design posture:

* **Network-free by construction.** The harness either accepts a caller that has
  already bound a deterministic ``Mock_LM`` via
  :func:`~finops_api.copilot.lm_config.build_mock_lm`, or it accepts a scripted
  mapping and binds the ``Mock_LM`` itself. When ``require_mock_lm`` is set
  (the default) it verifies the bound ``LM_Backend`` is the in-process
  :class:`~finops_api.copilot.lm_config.MockLM`, guaranteeing no external model
  endpoint is contacted (Requirements 15.1, 15.4). The module references the LM
  only through ``dspy.settings.lm`` (Requirement 1.6).
* **Generic over the capability module.** ``evaluate`` accepts a *module
  instance*; the output fields it compares are taken from each example's
  ``expected`` mapping, or from an explicit ``compare_fields`` override, or
  inferred from ``module.signature.output_fields`` — so the harness works for
  any module without knowing its concrete signature.
* **Deterministic.** Examples are evaluated in input order, comparisons are
  exact equality over the declared fields, and the aggregate counts are a pure
  function of the (deterministic) module outputs. Running the harness twice over
  the same examples and the same ``Mock_LM`` script yields an equal report
  (Requirement 15.2 posture).

The harness performs no ledger write and no persistence; it is a pure read-only
evaluator over advisory module output.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from typing import Any

import dspy

from .errors import CopilotConfigError
from .lm_config import MockLM, build_mock_lm

__all__ = [
    "LabeledExample",
    "ExampleResult",
    "EvalReport",
    "evaluate",
]


# A sentinel marking an output field the module did not produce at all, kept
# distinct from a produced ``None`` value.
_MISSING = object()


@dataclass(frozen=True)
class LabeledExample:
    """A single labeled evaluation example for a capability module.

    Attributes:
        inputs: The keyword arguments passed to the module's ``forward`` (i.e.
            a value for every declared input field the module consumes).
        expected: The expected output field values keyed by output field name.
            Only the fields present here are compared, so a caller may assert a
            subset of the module's declared outputs.
        name: An optional human-readable label used in the report for
            traceability. Defaults to the example's positional index when empty.
    """

    inputs: Mapping[str, Any]
    expected: Mapping[str, Any]
    name: str = ""


@dataclass(frozen=True)
class ExampleResult:
    """The per-example comparison of produced vs. expected output fields.

    Attributes:
        name: The example's label (or its positional index as a string).
        produced: The output field values the module produced for the compared
            fields. A field the module did not produce is omitted here and its
            per-field match is ``False``.
        expected: The expected output field values that were compared.
        field_matches: Per-field boolean equality of produced vs. expected.
        matched: ``True`` iff every compared field matched.
    """

    name: str
    produced: Mapping[str, Any]
    expected: Mapping[str, Any]
    field_matches: Mapping[str, bool]
    matched: bool


@dataclass(frozen=True)
class EvalReport:
    """The aggregate result of evaluating a capability over labeled examples.

    Attributes:
        results: Per-example comparisons, in the order the examples were given.
        passed: The number of examples whose every compared field matched.
        total: The total number of examples evaluated.
    """

    results: Sequence[ExampleResult] = field(default_factory=tuple)
    passed: int = 0
    total: int = 0

    @property
    def all_passed(self) -> bool:
        """Whether every evaluated example matched its expected output."""
        return self.total > 0 and self.passed == self.total

    @property
    def pass_rate(self) -> float:
        """The fraction of examples that matched, or ``0.0`` when empty."""
        return self.passed / self.total if self.total else 0.0

    def summary(self) -> str:
        """A short, deterministic, credential-free one-line summary."""
        return f"{self.passed}/{self.total} examples matched"


def _resolve_compare_fields(
    example: LabeledExample,
    compare_fields: Sequence[str] | None,
    module: dspy.Module,
) -> tuple[str, ...]:
    """Decide which output fields to compare for a given example.

    Precedence: an explicit ``compare_fields`` override, then the example's
    ``expected`` keys, then the module's declared signature output fields. The
    ordering is stable (sorted) so the report is deterministic.
    """
    if compare_fields is not None:
        return tuple(compare_fields)
    if example.expected:
        return tuple(sorted(example.expected.keys()))
    signature = getattr(module, "signature", None)
    output_fields = getattr(signature, "output_fields", None)
    if output_fields:
        return tuple(sorted(output_fields.keys()))
    return ()


def evaluate(
    capability_module: dspy.Module,
    examples: Sequence[LabeledExample],
    *,
    compare_fields: Sequence[str] | None = None,
    scripted: Mapping[str, Any] | None = None,
    require_mock_lm: bool = True,
) -> EvalReport:
    """Run a capability module over labeled examples and report comparisons.

    Each example's ``inputs`` are passed as keyword arguments to the module's
    ``forward``; the produced output fields are compared by exact equality
    against the example's ``expected`` values. The capability runs under a
    deterministic, network-free ``Mock_LM`` — either one the caller already
    bound, or one this function binds from ``scripted`` — so no external model
    endpoint is contacted (Requirement 15.4).

    Args:
        capability_module: Any capability :class:`dspy.Module` instance (e.g.
            ``SuggestionModule``/``ReconciliationModule``/``ChatModule``).
        examples: The fixed list of labeled examples to evaluate, in order.
        compare_fields: Optional explicit set of output field names to compare
            for every example; when ``None``, each example's ``expected`` keys
            are used (falling back to the module's declared output fields).
        scripted: Optional ``Mock_LM`` script. When provided, this function
            binds a fresh deterministic ``Mock_LM`` via ``build_mock_lm`` and
            restores the previously-bound LM afterwards. When ``None``, the
            caller is expected to have already bound a ``Mock_LM``.
        require_mock_lm: When ``True`` (default), verify the bound
            ``LM_Backend`` is the in-process :class:`MockLM`, guaranteeing the
            evaluation contacts no external endpoint.

    Returns:
        An :class:`EvalReport` with per-example produced-vs-expected
        comparisons, per-field match booleans, and the aggregate pass count.

    Raises:
        CopilotConfigError: If ``require_mock_lm`` is set and the bound LM is not
            a network-free :class:`MockLM` (so the run cannot be guaranteed
            offline).
    """
    previous_lm = dspy.settings.lm
    bound_here = False
    if scripted is not None:
        build_mock_lm(scripted)
        bound_here = True

    try:
        if require_mock_lm and not isinstance(dspy.settings.lm, MockLM):
            # Refuse to run unless we can guarantee the evaluation is offline.
            raise CopilotConfigError("COPILOT_LM_PROVIDER")

        results: list[ExampleResult] = []
        passed = 0
        for index, example in enumerate(examples):
            label = example.name or str(index)
            fields = _resolve_compare_fields(example, compare_fields, capability_module)

            prediction = capability_module(**dict(example.inputs))

            produced: dict[str, Any] = {}
            field_matches: dict[str, bool] = {}
            matched = True
            for field_name in fields:
                value = getattr(prediction, field_name, _MISSING)
                expected_value = example.expected.get(field_name, _MISSING)
                is_match = value is not _MISSING and value == expected_value
                field_matches[field_name] = is_match
                if value is not _MISSING:
                    produced[field_name] = value
                if not is_match:
                    matched = False

            if matched:
                passed += 1
            results.append(
                ExampleResult(
                    name=label,
                    produced=produced,
                    expected=dict(example.expected),
                    field_matches=field_matches,
                    matched=matched,
                )
            )

        return EvalReport(results=tuple(results), passed=passed, total=len(examples))
    finally:
        if bound_here:
            # Restore the LM that was bound before we scripted our own, so the
            # harness leaves no global binding behind.
            dspy.configure(lm=previous_lm)
