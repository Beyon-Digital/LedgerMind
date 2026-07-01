"""Composable prebuilt + custom DSPy modules for the AI Copilot capabilities.

This module assembles the :class:`dspy.Module` units that realize each
``Copilot_Capability``. Following ``design.md`` Component 3, the copilot
deliberately mixes **prebuilt** DSPy modules (``Predict``, ``ChainOfThought``,
``ReAct``) with **custom** ``dspy.Module`` subclasses that orchestrate those
prebuilt children, satisfying the PRD's "customizable, composable" requirement
(Requirements 2.1, 2.2).

Three custom modules are defined, one per advisory capability:

* :class:`SuggestionModule` wraps :class:`dspy.ChainOfThought` over
  :class:`~finops_api.copilot.signatures.CategorizeTransaction`.
* :class:`ReconciliationModule` wraps :class:`dspy.Predict` over
  :class:`~finops_api.copilot.signatures.ScoreMatch`, scoring each candidate
  system entity against a bank line and ranking them.
* :class:`ChatModule` wraps :class:`dspy.ReAct` over
  :class:`~finops_api.copilot.signatures.AnswerWithGrounding` with **read-only**
  grounding tools that can only inspect the acting tenant's grounding snapshot.

Cross-cutting invariants honored here:

* **Every declared output field is produced from the declared input fields.**
  Each ``forward`` accepts exactly the wrapped signature's declared input
  fields and returns a :class:`dspy.Prediction` carrying every declared output
  field of that signature (Requirements 2.3, 2.4).
* **Modules reference the LM only abstractly.** No module names a concrete
  provider; the ``LM_Backend`` is bound once via ``dspy.configure`` and reached
  through ``dspy.settings.lm`` (Requirement 1.6). Each module is therefore
  invocable in isolation under a deterministic ``Mock_LM`` (Requirements 2.5,
  15.2, 15.3).
* **Untrusted content stays data.** Untrusted free text (``transaction_text``,
  ``bank_transaction``, ``user_message``) is passed only as the declared data
  input field of the signature; it is never merged into an instruction
  (Requirement 10.1, enforced at the signature layer).
* **No model-generated money.** No module produces a monetary amount; numeric
  outputs are advisory confidence scores only (Requirement 14.1).
"""

from __future__ import annotations

import dspy

from .signatures import (
    AnswerWithGrounding,
    CategorizeTransaction,
    ScoreMatch,
)

__all__ = [
    "SuggestionModule",
    "ReconciliationModule",
    "ChatModule",
]


class SuggestionModule(dspy.Module):
    """Custom module producing an advisory categorization Suggestion.

    Composes a prebuilt :class:`dspy.ChainOfThought` over
    :class:`CategorizeTransaction`. Given the acting tenant's grounding snapshot
    and an untrusted transaction description, ``forward`` returns a
    :class:`dspy.Prediction` carrying every declared output field of
    :class:`CategorizeTransaction` — ``suggested_account`` and ``rationale``
    (Requirements 2.1, 2.2, 2.3, 2.4).

    The wrapped signature is exposed as :attr:`signature` so callers and tests
    can introspect the declared I/O contract this module conforms to.
    """

    #: The DSPy signature whose declared output fields this module produces.
    signature = CategorizeTransaction

    def __init__(self) -> None:
        super().__init__()
        # Prebuilt ChainOfThought child (Requirement 2.1) composed inside this
        # custom dspy.Module (Requirement 2.2).
        self.categorize = dspy.ChainOfThought(CategorizeTransaction)

    def forward(self, *, grounding: str, transaction_text: str) -> dspy.Prediction:
        """Produce a categorization Suggestion from grounding + transaction text.

        Args:
            grounding: The acting tenant's financial snapshot (trusted data).
            transaction_text: UNTRUSTED transaction description, supplied to the
                model strictly as a declared data field (Requirement 10.1).

        Returns:
            A :class:`dspy.Prediction` carrying ``suggested_account`` and
            ``rationale`` (every declared output field of the signature).
        """
        return self.categorize(grounding=grounding, transaction_text=transaction_text)


class ReconciliationModule(dspy.Module):
    """Custom module proposing a bank-transaction reconciliation match.

    Composes a prebuilt :class:`dspy.Predict` over :class:`ScoreMatch`. Given
    the acting tenant's grounding, an untrusted bank line, and a list of
    candidate system entities, ``forward`` scores every candidate and ranks
    them, returning the highest-confidence match. The returned
    :class:`dspy.Prediction` carries every declared output field of
    :class:`ScoreMatch` — ``match_confidence`` and ``rationale`` — alongside the
    selected ``matched_candidate`` (Requirements 2.1, 2.2, 2.3, 2.4).

    ``match_confidence`` is an advisory score, never a monetary value
    (Requirement 14.1).
    """

    #: The DSPy signature whose declared output fields this module produces.
    signature = ScoreMatch

    def __init__(self) -> None:
        super().__init__()
        # Prebuilt Predict child (Requirement 2.1) composed inside this custom
        # dspy.Module (Requirement 2.2).
        self.score = dspy.Predict(ScoreMatch)

    def forward(
        self,
        *,
        grounding: str,
        bank_transaction: str,
        candidates: list[str],
    ) -> dspy.Prediction:
        """Score and rank candidate matches for a bank transaction.

        Args:
            grounding: The acting tenant's financial snapshot (trusted data).
            bank_transaction: UNTRUSTED bank line, supplied strictly as a
                declared data field (Requirement 10.1).
            candidates: Candidate system-entity descriptions to compare against.

        Returns:
            A :class:`dspy.Prediction` carrying ``match_confidence`` and
            ``rationale`` (every declared output field of :class:`ScoreMatch`)
            for the best-ranked candidate, plus ``matched_candidate`` (the
            chosen candidate, or ``None`` when no candidate was supplied).
        """
        best_confidence: float = 0.0
        best_rationale: str = "No candidate entity was available to match."
        best_candidate: str | None = None

        for candidate in candidates:
            prediction = self.score(
                grounding=grounding,
                bank_transaction=bank_transaction,
                candidate_entity=candidate,
            )
            confidence = self._as_confidence(prediction.match_confidence)
            if best_candidate is None or confidence > best_confidence:
                best_confidence = confidence
                best_rationale = prediction.rationale
                best_candidate = candidate

        return dspy.Prediction(
            match_confidence=best_confidence,
            rationale=best_rationale,
            matched_candidate=best_candidate,
        )

    @staticmethod
    def _as_confidence(value: object) -> float:
        """Coerce a model confidence output to a float in a tolerant way.

        The ``Mock_LM`` and real models alike may return the confidence as a
        string; ranking only needs a comparable float. A non-numeric value
        ranks lowest so it never wins a comparison.
        """
        try:
            return float(value)  # type: ignore[arg-type]
        except (TypeError, ValueError):
            return 0.0


class ChatModule(dspy.Module):
    """Custom conversational module answering only from tenant grounding.

    Composes a prebuilt :class:`dspy.ReAct` over :class:`AnswerWithGrounding`
    with **read-only** grounding tools. The tools can only inspect the acting
    tenant's grounding snapshot supplied to ``forward``; they never mutate state
    and never reach outside the acting tenant's data (Requirements 2.1, 2.2,
    6.1, 6.2). ``forward`` returns a :class:`dspy.Prediction` carrying every
    declared output field of :class:`AnswerWithGrounding` — ``answer`` and
    ``proposed_action`` (Requirements 2.3, 2.4).
    """

    #: The DSPy signature whose declared output fields this module produces.
    signature = AnswerWithGrounding

    def __init__(self, *, max_iters: int = 6) -> None:
        super().__init__()
        # The grounding snapshot the read-only tools may inspect for the current
        # forward call. Set per invocation; tools never see another tenant's
        # data because grounding is always the acting tenant's snapshot.
        self._grounding: str = ""
        # Prebuilt ReAct child (Requirement 2.1) with read-only grounding tools,
        # composed inside this custom dspy.Module (Requirement 2.2).
        self.answer = dspy.ReAct(
            AnswerWithGrounding,
            tools=[self._read_grounding],
            max_iters=max_iters,
        )

    def _read_grounding(self, query: str) -> str:
        """Read-only tool: return the acting tenant's grounding snapshot.

        This tool only reads the grounding assembled for the acting tenant; it
        performs no mutation and accesses no other tenant's data. The ``query``
        argument is advisory and is not used to reach outside the snapshot.

        Args:
            query: A free-text description of what the model wants to look up.

        Returns:
            The acting tenant's grounding snapshot text.
        """
        return self._grounding

    def forward(self, *, grounding: str, user_message: str) -> dspy.Prediction:
        """Answer a chat message grounded only in the acting tenant's data.

        Args:
            grounding: The acting tenant's financial snapshot (trusted data),
                also made available to the read-only grounding tool.
            user_message: UNTRUSTED chat input, supplied strictly as a declared
                data field (Requirement 10.1).

        Returns:
            A :class:`dspy.Prediction` carrying ``answer`` and
            ``proposed_action`` (every declared output field of the signature).
        """
        self._grounding = grounding
        return self.answer(grounding=grounding, user_message=user_message)
