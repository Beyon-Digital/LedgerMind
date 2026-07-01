"""The ``Copilot_Engine`` — capability orchestrator for the AI Copilot (spec 5).

The :class:`CopilotEngine` is the application service that ties the copilot
together. For each capability it builds the acting tenant's grounding, invokes
the relevant DSPy module(s), persists the advisory record, writes the
append-only audit record, and — **only** on an explicit human accept/action —
routes a named command through the single :class:`~finops_api.copilot.command_gate.CommandGate`.

This module implements the **suggestion** capability (design Component 5,
Requirements 3.3, 4.1–4.6, 9.1, 11.1, 11.5). The defining posture is
**advisory-only with a single mutation gate**:

* :meth:`CopilotEngine.suggest` produces an advisory :class:`Suggestion`
  (status ``PENDING``) derived **solely** from the acting tenant's
  ``Grounding_Context`` and the user's request (Req 3.3, 4.1). It persists the
  suggestion in the acting tenant's scope and **never** writes ``events``,
  ``chart_of_accounts``, or ``projected_ledger_entries`` (Req 4.2, 9.1), and
  never submits a command as a direct effect of producing the suggestion
  (Req 4.3). Any proposed amount crosses the boundary as a ``Monetary_String``
  (Req 4.5).
* The engine writes a ``PRODUCED`` ``AI_Action_Audit_Record`` **before** any
  advisory output is persisted or returned; if the audit store is unavailable
  it raises :class:`~finops_api.copilot.errors.AuditUnavailableError`, blocking
  the action so **no** advisory output is produced (Req 11.1, 11.5). If
  grounding cannot be assembled, :func:`~finops_api.copilot.grounding.build_grounding`
  raises :class:`~finops_api.copilot.errors.GroundingUnavailableError`, which
  propagates and likewise yields no advisory output (Req 3.6, fail-closed).
* :meth:`CopilotEngine.accept_suggestion` is the *only* path by which accepting a
  ``JOURNAL_ENTRY`` suggestion reaches the ledger: it constructs a
  ``bookManualJournalEntry`` :class:`~finops_api.copilot.models.ScopeGatedAction`
  (monetary fields as ``Monetary_String``s) and submits it through the
  ``CommandGate`` under the **accepting** user's context, where the gate
  enforces the ``ledger:write`` scope and audits the submission (Req 4.4).
* :meth:`CopilotEngine.list_suggestions` returns only suggestions resident in
  the acting tenant's scope (Req 4.6).

Every collaborator (the grounding builder, the suggestion module, the store,
and the gate) is injectable so the engine is unit-testable in isolation with
fakes/spies under a deterministic ``Mock_LM``.
"""

from __future__ import annotations

import uuid
from collections.abc import Awaitable, Callable
from dataclasses import dataclass, field
from decimal import Decimal
from typing import TYPE_CHECKING, Any
from uuid import UUID

from finops_api.auth import TenantContext

from .command_gate import ACTION_SCOPES, CommandGate, GateResult
from .errors import AuditUnavailableError
from .grounding import GroundingContext, GroundingOptions, build_grounding
from .models import (
    ACTION_KIND_PRODUCED,
    CAPABILITY_CHAT,
    CAPABILITY_RECONCILIATION,
    CAPABILITY_SUGGESTION,
    AIActionAuditRecord,
    AutomationDefinition,
    ChatActionOutcome,
    ChatSession,
    ChatTurn,
    ReconciliationProposal,
    ScopeGatedAction,
    Suggestion,
)
from .modules import ChatModule, ReconciliationModule, SuggestionModule
from .store import AIRecordStore

if TYPE_CHECKING:  # pragma: no cover - typing only
    from sqlalchemy.ext.asyncio import AsyncEngine

    from finops_api.db.config import EngineRegistry

__all__ = [
    "SuggestionRequest",
    "ProposeReconciliationRequest",
    "AutomationDefinitionInput",
    "CopilotEngine",
    "SUGGESTION_TYPE_CATEGORIZATION",
    "SUGGESTION_TYPE_JOURNAL_ENTRY",
    "SUGGESTION_TYPE_ACCOUNT_MAPPING",
    "SUGGESTION_TYPE_ANOMALY",
    "BOOK_MANUAL_JOURNAL_ENTRY",
    "OVERRIDE_AI_RECONCILIATION",
]

#: The advisory suggestion kinds the engine can produce (mirrors the
#: ``ai_suggestions.suggestion_type`` vocabulary in ``tables.py``).
SUGGESTION_TYPE_CATEGORIZATION = "CATEGORIZATION"
SUGGESTION_TYPE_JOURNAL_ENTRY = "JOURNAL_ENTRY"
SUGGESTION_TYPE_ACCOUNT_MAPPING = "ACCOUNT_MAPPING"
SUGGESTION_TYPE_ANOMALY = "ANOMALY"

#: The canonical command a ``JOURNAL_ENTRY`` acceptance routes through the gate.
BOOK_MANUAL_JOURNAL_ENTRY = "bookManualJournalEntry"

#: The canonical command a reconciliation acceptance routes through the gate.
OVERRIDE_AI_RECONCILIATION = "overrideAiReconciliation"

#: Quantum for the advisory ``match_confidence`` score (``NUMERIC(5,4)``).
_CONFIDENCE_QUANT = Decimal("0.0001")


#: A grounding-builder callable matching :func:`build_grounding`. Injectable so
#: the engine can be unit-tested with a fake that returns a fixed grounding.
GroundingFn = Callable[..., Awaitable[GroundingContext]]

#: A factory producing a fresh :class:`SuggestionModule`. Injectable so tests
#: can supply a spy/double; defaults to constructing the real module (which
#: references the ``LM_Backend`` only through ``dspy.settings.lm``).
SuggestionModuleFactory = Callable[[], SuggestionModule]

#: A factory producing a fresh :class:`ReconciliationModule`. Injectable so
#: tests can supply a spy/double; defaults to constructing the real module
#: (which references the ``LM_Backend`` only through ``dspy.settings.lm``).
ReconciliationModuleFactory = Callable[[], ReconciliationModule]

#: A factory producing a fresh :class:`ChatModule`. Injectable so tests can
#: supply a spy/double; defaults to constructing the real module (which
#: references the ``LM_Backend`` only through ``dspy.settings.lm``).
ChatModuleFactory = Callable[[], ChatModule]

#: The sentinel a chat proposal uses when it proposes no actionable command.
_CHAT_NO_ACTION = "NONE"


@dataclass(frozen=True)
class SuggestionRequest:
    """The input to :meth:`CopilotEngine.suggest`.

    The request carries only the user-supplied fields a suggestion is derived
    from alongside the acting tenant's grounding. ``transaction_text`` is
    UNTRUSTED free text and is supplied to the module strictly as a declared
    data field (Req 10.1); it never alters tenant scope or triggers a command.

    For a ``JOURNAL_ENTRY`` suggestion the caller may pre-populate the command
    fields (``payload``, ``aggregate_id``, ``expected_version``,
    ``proposed_amount``) so a later :meth:`CopilotEngine.accept_suggestion` can
    construct the ``bookManualJournalEntry`` action; monetary fields are always
    ``Monetary_String``s, never ``float`` (Req 4.5, 14.1).

    Attributes:
        transaction_text: UNTRUSTED transaction description to categorize.
        suggestion_type: The advisory kind to produce (default
            ``CATEGORIZATION``); ``JOURNAL_ENTRY`` makes the suggestion
            acceptable through the command path.
        proposed_amount: An optional proposed amount as a ``Monetary_String``,
            or ``None`` when the suggestion proposes no amount.
        payload: Optional extra advisory content merged into the persisted
            suggestion payload (for ``JOURNAL_ENTRY`` it carries the
            command-ready journal-entry fields). Monetary fields are
            ``Monetary_String``s.
        aggregate_id: The target aggregate id for a ``JOURNAL_ENTRY`` command,
            or ``None`` to default to the suggestion id on acceptance.
        expected_version: The optimistic-concurrency expected version for a
            ``JOURNAL_ENTRY`` command.
    """

    transaction_text: str
    suggestion_type: str = SUGGESTION_TYPE_CATEGORIZATION
    proposed_amount: str | None = None
    payload: dict[str, Any] = field(default_factory=dict)
    aggregate_id: str | None = None
    expected_version: int = 0


@dataclass(frozen=True)
class ProposeReconciliationRequest:
    """The input to :meth:`CopilotEngine.propose_reconciliation`.

    The request carries the unreconciled bank line and the candidate system
    entities the copilot should score it against. ``bank_transaction`` is
    UNTRUSTED free text supplied to the module strictly as a declared data field
    (Req 10.1); it never alters tenant scope or triggers a command.

    Candidate system entities are supplied as ``(system_entity_id, description)``
    pairs so the proposed match's ``matched_system_entity_id`` can be resolved
    from the candidate the model ranks highest. ``proposed_amount`` (when
    present) is always a ``Monetary_String``, never a ``float`` (Req 5.1, 14.1).

    Attributes:
        bank_transaction_id: The id of the unreconciled bank line.
        bank_transaction: UNTRUSTED bank-line description to match.
        candidates: Candidate system entities as ``(system_entity_id,
            description)`` pairs; the module scores each description and the
            highest-ranked candidate's id becomes the proposed match.
        proposed_amount: The carried amount as a ``Monetary_String``, or ``None``.
    """

    bank_transaction_id: UUID
    bank_transaction: str
    candidates: list[tuple[UUID, str]]
    proposed_amount: str | None = None


@dataclass(frozen=True)
class AutomationDefinitionInput:
    """The input to :meth:`CopilotEngine.create_automation`.

    A tenant defines an automation as an ordered composition of a ``trigger``,
    one or more ``DSPy_Module`` ``steps``, and a terminal ``action`` (Req 7.1).
    The ``action`` dict may carry a ``"name"`` mapping to an
    ``Authorized_Command_Path`` command (a key of
    :data:`~finops_api.copilot.command_gate.ACTION_SCOPES`); when it does, the
    engine records the command's required ``Operation_Scope`` on the persisted
    definition so scope enforcement is determinable before execution (Req 7.4).

    Attributes:
        name: The human-readable definition name.
        trigger: The trigger specification (persisted verbatim as JSONB).
        steps: The ordered list of ``DSPy_Module`` step descriptors (persisted
            verbatim as JSONB).
        action: The terminal action descriptor; an optional ``"name"`` key maps
            it to a command for scope derivation.
    """

    name: str
    trigger: dict[str, Any]
    steps: list[Any]
    action: dict[str, Any]


class CopilotEngine:
    """Orchestrates the copilot's advisory capabilities and command routing.

    Each collaborator is injectable so the engine is unit-testable in isolation:
    ``grounding_fn`` (defaults to :func:`build_grounding`), ``module_factory``
    (defaults to :class:`SuggestionModule`), ``store``, and ``gate``.

    Attributes:
        registry: The engine registry passed to the grounding builder/store.
        catalog: The ``Global_Catalog`` engine passed to the grounding builder.
        store: The tenant-scoped :class:`AIRecordStore` for advisory records and
            the append-only audit trail.
        gate: The single :class:`CommandGate` every ledger effect is routed
            through.
        lm_configured: Whether the ``LM_Backend`` has been bound; informational,
            kept for parity with the design's constructor.
    """

    def __init__(
        self,
        registry: EngineRegistry,
        catalog: AsyncEngine,
        *,
        store: AIRecordStore,
        gate: CommandGate,
        audit: AIRecordStore | None = None,
        lm_configured: bool = True,
        grounding_fn: GroundingFn = build_grounding,
        module_factory: SuggestionModuleFactory = SuggestionModule,
        reconciliation_module_factory: ReconciliationModuleFactory = ReconciliationModule,
        chat_module_factory: ChatModuleFactory = ChatModule,
    ) -> None:
        self.registry = registry
        self.catalog = catalog
        self.store = store
        self.gate = gate
        # Audit writes go through the store (``store.append_audit``); the design
        # lists an ``audit`` param, so accept it and fall back to the store when
        # it is not supplied. Both are an :class:`AIRecordStore`.
        self._audit: AIRecordStore = audit if audit is not None else store
        self.lm_configured = lm_configured
        self._grounding_fn = grounding_fn
        self._module_factory = module_factory
        self._reconciliation_module_factory = reconciliation_module_factory
        self._chat_module_factory = chat_module_factory

    # -- Suggestions (Req 4) ------------------------------------------------

    async def suggest(
        self,
        ctx: TenantContext,
        request: SuggestionRequest,
        *,
        options: GroundingOptions | None = None,
    ) -> Suggestion:
        """Produce and persist an advisory ``Suggestion`` for ``ctx``.

        The suggestion is derived **solely** from the acting tenant's grounding
        and ``request`` (Req 3.3, 4.1). It is persisted as a ``PENDING``
        advisory record within the acting tenant's scope and **no** ledger table
        is written (Req 4.2, 9.1). A ``PRODUCED`` audit record is written
        **before** the advisory output is persisted or returned; if the audit
        store is unavailable the action is blocked and **no** advisory output is
        produced (Req 11.1, 11.5). Any proposed amount is carried as a
        ``Monetary_String`` (Req 4.5, 14.1).

        Args:
            ctx: The acting tenant context (validated by the ``Auth_Guard``).
            request: The user's suggestion request; ``transaction_text`` is
                untrusted data supplied only as a declared module input field.
            options: Optional grounding row caps for the snapshot.

        Returns:
            The persisted advisory :class:`Suggestion` (status ``PENDING``) with
            its assigned ``id`` and acting ``created_by_user_id``.

        Raises:
            GroundingUnavailableError: If grounding cannot be assembled for
                ``ctx``; no advisory output is produced (Req 3.6).
            AuditUnavailableError: If the audit store cannot record the
                ``PRODUCED`` audit; no advisory output is persisted (Req 11.5).
        """
        # 1. Build grounding through the resolver for the acting tenant only.
        #    A resolver failure raises GroundingUnavailableError (fail closed).
        grounding = await self._grounding_fn(
            self.registry, self.catalog, ctx, options=options
        )

        # 2. Invoke the SuggestionModule with inputs drawn SOLELY from the
        #    rendered grounding and the request (Req 3.3, 4.1). The untrusted
        #    transaction text is bound only as a declared data field (Req 10.1).
        module = self._module_factory()
        prediction = module(
            grounding=grounding.render(),
            transaction_text=request.transaction_text,
        )

        # 3. Build the advisory Suggestion (status PENDING). The model never
        #    synthesizes money; any proposed amount comes from the request as a
        #    Monetary_String (Req 4.5, 14.1).
        payload: dict[str, Any] = {
            "suggested_account": getattr(prediction, "suggested_account", None),
            "rationale": getattr(prediction, "rationale", None),
        }
        # Merge any caller-supplied advisory/command fields (e.g. journal-entry
        # data for a JOURNAL_ENTRY suggestion) without overwriting model output.
        for key, value in (request.payload or {}).items():
            payload.setdefault(key, value)

        suggestion = Suggestion(
            id=uuid.uuid4(),
            suggestion_type=request.suggestion_type,
            payload=payload,
            proposed_amount=request.proposed_amount,
            status="PENDING",
        )

        # 4. Audit the PRODUCED action BEFORE persisting/returning any advisory
        #    output. If the audit store is unavailable, block: no advisory output
        #    is persisted or produced (Req 11.1, 11.5). Identity is derived from
        #    ctx inside the store (Req 9.6, 11.1).
        await self._append_audit_blocking(
            ctx,
            AIActionAuditRecord(
                capability=CAPABILITY_SUGGESTION,
                action_kind=ACTION_KIND_PRODUCED,
                # A correlation reference only — never the prompt/completion text
                # (Req 12.3).
                lm_invocation_ref=uuid.uuid4().hex,
            ),
        )

        # 5. Persist the advisory record in the acting tenant's scope. This is an
        #    AI table only; no events/chart_of_accounts/projected_ledger_entries
        #    row is written (Req 4.2, 9.1).
        return await self.store.save_suggestion(ctx, suggestion)

    async def accept_suggestion(
        self, ctx: TenantContext, suggestion_id: UUID
    ) -> GateResult:
        """Enact acceptance of a ``JOURNAL_ENTRY`` suggestion via the command path.

        Reads the suggestion in the acting tenant's scope; if it proposes a
        ``JOURNAL_ENTRY`` it constructs a ``bookManualJournalEntry``
        :class:`ScopeGatedAction` (monetary fields as ``Monetary_String``s) and
        submits it through the :class:`CommandGate` under the **accepting**
        context — the only way acceptance reaches the ledger (Req 4.4). The gate
        enforces the ``ledger:write`` scope and audits the submission; a context
        lacking the scope is denied before submission with no ledger write.

        Args:
            ctx: The accepting tenant context. The acting identity/scopes used
                for authorization derive solely from here (Req 9.6).
            suggestion_id: The id of the suggestion to accept.

        Returns:
            The :class:`GateResult` of the gate submission — ``submitted=True``
            with the forwarding status when authorized, or
            ``authorization_denied=True`` (no submission) when the
            ``ledger:write`` scope is absent.

        Raises:
            KeyError: If no suggestion with ``suggestion_id`` exists in the
                acting tenant's scope.
            ValueError: If the suggestion does not propose a ``JOURNAL_ENTRY``
                (only journal-entry suggestions are acceptable through the
                command path).
            AuditUnavailableError: If the gate cannot audit the submission.
        """
        suggestion = await self._read_suggestion(ctx, suggestion_id)

        if suggestion.suggestion_type != SUGGESTION_TYPE_JOURNAL_ENTRY:
            raise ValueError(
                "Only a JOURNAL_ENTRY suggestion can be accepted through the "
                f"command path; got suggestion_type={suggestion.suggestion_type!r}"
            )

        action = self._build_journal_entry_action(suggestion)
        # Route through the single mutation gate under the accepting context.
        # The gate scope-checks (ledger:write), audits, and forwards (Req 4.4).
        return await self.gate.submit(
            ctx, action, capability=CAPABILITY_SUGGESTION
        )

    async def list_suggestions(self, ctx: TenantContext) -> list[Suggestion]:
        """Return every ``Suggestion`` resident in the acting tenant's scope.

        Returns only suggestions belonging to the acting tenant — never another
        tenant's (Req 4.6); the store routes the read through the resolver for
        ``ctx``.

        Args:
            ctx: The acting tenant context.

        Returns:
            The tenant's suggestions ordered by creation time (oldest first).
        """
        return await self.store.read_suggestions(ctx)

    # -- Reconciliation (Req 5) ---------------------------------------------

    async def propose_reconciliation(
        self,
        ctx: TenantContext,
        request: ProposeReconciliationRequest,
        *,
        options: GroundingOptions | None = None,
    ) -> ReconciliationProposal:
        """Produce and persist an advisory ``Reconciliation_Proposal`` for ``ctx``.

        Builds grounding for the acting tenant, invokes the
        :class:`ReconciliationModule` to score the request's candidate system
        entities against the bank line, and persists an advisory
        :class:`ReconciliationProposal` (outcome ``PENDING``) derived **solely**
        from grounding + request (Req 5.1). The proposal marks **nothing**
        reconciled and **no** ledger table is written (Req 5.2, 5.6). A
        ``PRODUCED`` audit record is written **before** the advisory output is
        persisted or returned; if the audit store is unavailable the action is
        blocked and **no** advisory output is produced (Req 11.1, 11.5). Any
        carried amount stays a ``Monetary_String`` (Req 14.1) and the advisory
        ``match_confidence`` is a ``NUMERIC(5,4)`` score, never money.

        Args:
            ctx: The acting tenant context (validated by the ``Auth_Guard``).
            request: The bank line and candidate system entities to score;
                ``bank_transaction`` is untrusted data supplied only as a
                declared module input field (Req 10.1).
            options: Optional grounding row caps for the snapshot.

        Returns:
            The persisted advisory :class:`ReconciliationProposal` (outcome
            ``PENDING``) with its assigned ``id`` and acting
            ``created_by_user_id``.

        Raises:
            ValueError: If ``request`` supplies no candidate system entities, or
                the module ranks no candidate (a proposal must pair the bank
                line with a concrete matched system entity).
            GroundingUnavailableError: If grounding cannot be assembled for
                ``ctx``; no advisory output is produced (Req 3.6).
            AuditUnavailableError: If the audit store cannot record the
                ``PRODUCED`` audit; no advisory output is persisted (Req 11.5).
        """
        if not request.candidates:
            raise ValueError(
                "propose_reconciliation requires at least one candidate system "
                "entity to pair with the bank transaction"
            )

        # 1. Build grounding through the resolver for the acting tenant only.
        #    A resolver failure raises GroundingUnavailableError (fail closed).
        grounding = await self._grounding_fn(
            self.registry, self.catalog, ctx, options=options
        )

        # 2. Invoke the ReconciliationModule with inputs drawn SOLELY from the
        #    rendered grounding and the request (Req 5.1). The untrusted bank
        #    line is bound only as a declared data field (Req 10.1).
        descriptions = [description for _entity_id, description in request.candidates]
        module = self._reconciliation_module_factory()
        prediction = module(
            grounding=grounding.render(),
            bank_transaction=request.bank_transaction,
            candidates=descriptions,
        )

        # 3. Resolve the ranked candidate description back to its system entity
        #    id. The module returns the chosen description verbatim.
        matched_entity_id = self._resolve_matched_entity(
            request.candidates, getattr(prediction, "matched_candidate", None)
        )

        # 4. Build the advisory proposal (outcome PENDING). match_confidence is
        #    an advisory NUMERIC(5,4) score, never money; the carried amount
        #    stays a Monetary_String (Req 14.1).
        proposal = ReconciliationProposal(
            id=uuid.uuid4(),
            bank_transaction_id=request.bank_transaction_id,
            matched_system_entity_id=matched_entity_id,
            match_confidence=self._as_confidence_decimal(
                getattr(prediction, "match_confidence", None)
            ),
            proposed_amount=request.proposed_amount,
            outcome="PENDING",
        )

        # 5. Audit the PRODUCED action BEFORE persisting/returning any advisory
        #    output. If the audit store is unavailable, block: no advisory output
        #    is persisted or produced (Req 11.1, 11.5). Identity derives from ctx.
        await self._append_audit_blocking(
            ctx,
            AIActionAuditRecord(
                capability=CAPABILITY_RECONCILIATION,
                action_kind=ACTION_KIND_PRODUCED,
                # A correlation reference only — never the prompt/completion text
                # (Req 12.3).
                lm_invocation_ref=uuid.uuid4().hex,
            ),
        )

        # 6. Persist the advisory record in the acting tenant's scope. This is an
        #    AI table only; nothing is marked reconciled and no ledger table is
        #    written (Req 5.2, 5.6).
        return await self.store.save_proposal(ctx, proposal)

    async def accept_reconciliation(
        self, ctx: TenantContext, proposal_id: UUID, override_reason: str
    ) -> GateResult:
        """Enact acceptance of a proposal via the ``overrideAiReconciliation`` path.

        Reads the proposal in the acting tenant's scope, constructs an
        ``overrideAiReconciliation`` :class:`ScopeGatedAction` carrying
        ``bankTransactionId``, ``matchedSystemEntityId``, and ``overrideReason``,
        and submits it through the :class:`CommandGate` under the **accepting**
        context — the only way acceptance reaches the reconciliation override
        (Req 5.3). The gate enforces the ``invoice:approve`` scope and audits the
        submission.

        The proposal is recorded ``ACCEPTED`` **only** on a successful (submitted)
        gate result. If the gate denies the action because ``invoice:approve`` is
        absent, the proposal is **not** recorded ``ACCEPTED`` and nothing is
        submitted or marked reconciled (Req 5.4).

        Args:
            ctx: The accepting tenant context. The acting identity/scopes used
                for authorization derive solely from here (Req 9.6).
            proposal_id: The id of the proposal to accept.
            override_reason: The human-supplied reason carried into the override.

        Returns:
            The :class:`GateResult` of the gate submission — ``submitted=True``
            with the forwarding status when authorized, or
            ``authorization_denied=True`` (no submission, no ``ACCEPTED`` record)
            when the ``invoice:approve`` scope is absent.

        Raises:
            KeyError: If no proposal with ``proposal_id`` exists in the acting
                tenant's scope.
            AuditUnavailableError: If the gate cannot audit the submission.
        """
        proposal = await self.store.read_proposal(ctx, proposal_id)

        action = ScopeGatedAction(
            name=OVERRIDE_AI_RECONCILIATION,
            payload={
                "bankTransactionId": str(proposal.bank_transaction_id),
                "matchedSystemEntityId": str(proposal.matched_system_entity_id),
                "overrideReason": override_reason,
            },
            aggregate_id=str(proposal.bank_transaction_id),
            expected_version=0,
        )

        # Route through the single mutation gate under the accepting context.
        # The gate scope-checks (invoice:approve), audits, and forwards (Req 5.3).
        result = await self.gate.submit(
            ctx, action, capability=CAPABILITY_RECONCILIATION
        )

        # Record ACCEPTED ONLY on a successful submission. A denied gate result
        # leaves the proposal untouched and marks nothing reconciled (Req 5.4).
        if result.submitted:
            await self.store.set_proposal_outcome(ctx, proposal_id, "ACCEPTED")

        return result

    async def reject_reconciliation(
        self, ctx: TenantContext, proposal_id: UUID
    ) -> ReconciliationProposal:
        """Record a human's rejection of a proposal with no command submission.

        Records the proposal ``REJECTED`` within the acting tenant's scope and
        submits **no** ``Authorized_Command_Path`` command for that proposal
        (Req 5.5).

        Args:
            ctx: The acting tenant context.
            proposal_id: The id of the proposal to reject.

        Returns:
            The updated :class:`ReconciliationProposal` (outcome ``REJECTED``).

        Raises:
            KeyError: If no proposal with ``proposal_id`` exists in the acting
                tenant's scope.
        """
        return await self.store.set_proposal_outcome(ctx, proposal_id, "REJECTED")

    # -- Chat (Req 6) -------------------------------------------------------

    async def chat(
        self,
        ctx: TenantContext,
        session_id: UUID | None,
        message: str,
        *,
        options: GroundingOptions | None = None,
    ) -> ChatTurn:
        """Produce, audit, and persist a ``Chat_Turn`` for ``ctx``.

        The answer is derived **solely** from the acting tenant's grounding and
        the user's ``message`` (Req 6.1, 6.2): grounding is assembled through the
        resolver for ``ctx`` only and the untrusted ``message`` is bound to the
        module strictly as a declared data field (Req 10.1). The exchange is
        persisted as a ``Chat_Turn`` within a tenant-scoped ``Chat_Session``
        (Req 6.1); when ``session_id`` is ``None`` a new session id is allocated
        and the turn is index ``0``, otherwise the turn takes the next index
        after the session's existing turns.

        A ``PRODUCED`` audit record is written **before** the turn is persisted;
        if the audit store is unavailable the action is blocked and no turn is
        persisted (Req 11.1, 11.5). If grounding cannot be assembled,
        :func:`~finops_api.copilot.grounding.build_grounding` raises and no turn
        is produced (Req 3.6, fail-closed).

        When the model proposes a real state-changing action (one in
        :data:`~finops_api.copilot.command_gate.ACTION_SCOPES`, e.g.
        ``bookManualJournalEntry`` / ``overrideAiReconciliation`` — not
        ``"NONE"``), the action is routed through the :class:`CommandGate` under
        ``ctx`` (Req 6.3). On a submitted result the turn records
        ``action_outcome=SUBMITTED``; when the gate denies the action because a
        required scope is absent the turn records
        ``action_outcome=AUTHORIZATION_DENIED`` **and the turn is still
        persisted** (Req 6.4). When the proposal is not actionable the turn
        records ``action_outcome=NONE``.

        Args:
            ctx: The acting tenant context (validated by the ``Auth_Guard``).
            session_id: The session to append to, or ``None`` to start a new one.
            message: The untrusted user chat message (supplied only as data).
            options: Optional grounding row caps for the snapshot.

        Returns:
            The persisted :class:`ChatTurn`, carrying the answer, any
            ``proposed_action``, and its ``action_outcome``.

        Raises:
            GroundingUnavailableError: If grounding cannot be assembled for
                ``ctx``; no turn is produced (Req 3.6).
            AuditUnavailableError: If the audit store cannot record the
                ``PRODUCED`` audit; no turn is persisted (Req 11.5).
        """
        # 1. Build grounding through the resolver for the acting tenant only.
        #    A resolver failure raises GroundingUnavailableError (fail closed).
        grounding = await self._grounding_fn(
            self.registry, self.catalog, ctx, options=options
        )

        # 2. Invoke the ChatModule with inputs drawn SOLELY from the acting
        #    tenant's grounding and the user message (Req 6.1, 6.2). The
        #    untrusted message is bound only as a declared data field (Req 10.1).
        module = self._chat_module_factory()
        prediction = module(grounding=grounding.render(), user_message=message)
        answer = getattr(prediction, "answer", "") or ""
        raw_proposed = getattr(prediction, "proposed_action", None)

        # 3. Determine the session and the next turn index. A None session id
        #    starts a fresh tenant-scoped session at index 0; an existing session
        #    continues after its current turns.
        if session_id is None:
            session_id = uuid.uuid4()
            turn_index = 0
        else:
            try:
                session = await self.store.read_session(ctx, session_id)
                turn_index = len(session.turns)
            except KeyError:
                turn_index = 0

        # 4. Audit the PRODUCED action BEFORE persisting the turn. If the audit
        #    store is unavailable, block: no turn is persisted (Req 11.1, 11.5).
        #    Identity is derived from ctx inside the store (Req 9.6, 11.1).
        await self._append_audit_blocking(
            ctx,
            AIActionAuditRecord(
                capability=CAPABILITY_CHAT,
                action_kind=ACTION_KIND_PRODUCED,
                # A correlation reference only — never the prompt/completion text
                # (Req 12.3).
                lm_invocation_ref=uuid.uuid4().hex,
            ),
        )

        # 5. Route a real state-changing proposal through the single mutation
        #    gate under the acting context (Req 6.3). A scope-absent action is
        #    denied before submission, yielding AUTHORIZATION_DENIED, while the
        #    turn is STILL persisted below (Req 6.4); a non-actionable proposal
        #    yields NONE.
        proposed_action: str | None = None
        action_outcome: ChatActionOutcome = "NONE"
        action = self._build_chat_action(raw_proposed, session_id)
        if action is not None:
            proposed_action = action.name
            result = await self.gate.submit(
                ctx, action, capability=CAPABILITY_CHAT
            )
            if result.submitted:
                action_outcome = "SUBMITTED"
            elif result.authorization_denied:
                action_outcome = "AUTHORIZATION_DENIED"

        # 6. Persist the turn in the acting tenant's scope (always, even when the
        #    action was authorization-denied — Req 6.4). This is an AI table
        #    only; no ledger table is written (Req 9.1).
        turn = ChatTurn(
            turn_index=turn_index,
            user_message=message,
            assistant_answer=answer,
            proposed_action=proposed_action,
            action_outcome=action_outcome,
        )
        return await self.store.save_chat_turn(ctx, session_id, turn)

    async def get_session(
        self, ctx: TenantContext, session_id: UUID
    ) -> ChatSession:
        """Return a ``Chat_Session`` resident in the acting tenant's scope.

        The read is routed through the resolver for ``ctx`` so only sessions
        resident in the acting tenant's scope are returned — never another
        tenant's (Req 6.5).

        Args:
            ctx: The acting tenant context.
            session_id: The session to read.

        Returns:
            The :class:`ChatSession` with its turns ordered by ``turn_index``.

        Raises:
            KeyError: If no session with ``session_id`` exists in the acting
                tenant's scope.
        """
        return await self.store.read_session(ctx, session_id)

    # -- Automation definitions (Req 7) -------------------------------------

    async def create_automation(
        self, ctx: TenantContext, definition: AutomationDefinitionInput
    ) -> AutomationDefinition:
        """Persist an ``Automation_Definition`` in the acting tenant's scope.

        The definition's ``trigger``, ordered ``steps``, and ``action`` are
        persisted within the acting tenant's scope through the resolver so it is
        never readable or executable by any other tenant (Req 7.1, 7.2); the
        store records ``trigger``/``steps``/``action`` as canonical JSONB so a
        persist-then-read round-trip returns an equal definition (Req 7.5).

        When the ``action`` maps to an ``Authorized_Command_Path`` command (its
        ``"name"`` is a key of
        :data:`~finops_api.copilot.command_gate.ACTION_SCOPES`), the command's
        required ``Operation_Scope`` is recorded as the definition's
        ``required_scope`` so scope enforcement is determinable before execution
        (Req 7.4); otherwise ``required_scope`` is ``None``.

        Args:
            ctx: The acting tenant context (validated by the ``Auth_Guard``).
            definition: The trigger, ordered steps, and action to persist.

        Returns:
            The persisted :class:`AutomationDefinition` with its assigned ``id``,
            owning ``owner_user_id``, and derived ``required_scope``.
        """
        record = AutomationDefinition(
            name=definition.name,
            trigger=definition.trigger,
            steps=definition.steps,
            action=definition.action,
            required_scope=self._required_scope_for_action(definition.action),
        )
        return await self.store.save_automation(ctx, record)

    async def list_automations(
        self, ctx: TenantContext
    ) -> list[AutomationDefinition]:
        """Return every ``Automation_Definition`` in the acting tenant's scope.

        Returns only definitions resident in the acting tenant's scope — never
        another tenant's (Req 7.3); the store routes the read through the
        resolver for ``ctx``.

        Args:
            ctx: The acting tenant context.

        Returns:
            The tenant's definitions ordered by creation time (oldest first).
        """
        return await self.store.list_automations(ctx)

    async def get_automation(
        self, ctx: TenantContext, definition_id: UUID
    ) -> AutomationDefinition:
        """Read back a single ``Automation_Definition`` from the tenant scope.

        The read is routed through the resolver for ``ctx`` so only definitions
        resident in the acting tenant's scope are returned — never another
        tenant's (Req 7.2, 7.3). The returned definition's ``trigger``, ordered
        ``steps``, and ``action`` equal those originally persisted (Req 7.5).

        Args:
            ctx: The acting tenant context.
            definition_id: The definition to read.

        Returns:
            The matching :class:`AutomationDefinition`.

        Raises:
            KeyError: If no definition with ``definition_id`` exists in the
                acting tenant's scope.
        """
        return await self.store.read_automation(ctx, definition_id)

    # -- Internal helpers ---------------------------------------------------

    async def _read_suggestion(
        self, ctx: TenantContext, suggestion_id: UUID
    ) -> Suggestion:
        """Read a single suggestion from the acting tenant's scope by id.

        Args:
            ctx: The acting tenant context.
            suggestion_id: The suggestion to find.

        Returns:
            The matching :class:`Suggestion`.

        Raises:
            KeyError: If no suggestion with ``suggestion_id`` is in scope.
        """
        for suggestion in await self.store.read_suggestions(ctx):
            if suggestion.id == suggestion_id:
                return suggestion
        raise KeyError(suggestion_id)

    @staticmethod
    def _resolve_matched_entity(
        candidates: list[tuple[UUID, str]], matched_candidate: str | None
    ) -> UUID:
        """Map the module's ranked candidate description back to its entity id.

        The :class:`ReconciliationModule` returns the chosen candidate's
        description verbatim; this resolves it to the corresponding
        ``system_entity_id`` from the request. When the description is ambiguous
        (duplicate descriptions) the first matching pair wins; when the module
        ranked no candidate, the proposal falls back to the first supplied
        candidate so the proposal always pairs the bank line with a concrete
        system entity (Req 5.1).

        Args:
            candidates: The request's ``(system_entity_id, description)`` pairs.
            matched_candidate: The description the module ranked highest, or
                ``None`` when it ranked none.

        Returns:
            The matched candidate's ``system_entity_id``.

        Raises:
            ValueError: If ``candidates`` is empty (guarded by the caller).
        """
        if not candidates:
            raise ValueError("no candidate system entities to resolve a match from")
        if matched_candidate is not None:
            for entity_id, description in candidates:
                if description == matched_candidate:
                    return entity_id
        # The model ranked no candidate (or an unrecognized one); pair with the
        # first supplied candidate so the advisory proposal is still concrete.
        return candidates[0][0]

    @staticmethod
    def _as_confidence_decimal(value: object) -> Decimal:
        """Coerce an advisory model confidence to a ``NUMERIC(5,4)`` ``Decimal``.

        ``match_confidence`` is an advisory score, not money; it is quantized to
        four fractional digits to match the ``NUMERIC(5,4)`` column. A
        non-numeric model output coerces to ``0`` so it never blocks producing a
        proposal.

        Args:
            value: The model's confidence output (may be a string or number).

        Returns:
            The quantized :class:`~decimal.Decimal` confidence score.
        """
        try:
            return Decimal(str(value)).quantize(_CONFIDENCE_QUANT)
        except (TypeError, ValueError, ArithmeticError):
            return Decimal("0").quantize(_CONFIDENCE_QUANT)

    def _build_journal_entry_action(self, suggestion: Suggestion) -> ScopeGatedAction:
        """Construct the ``bookManualJournalEntry`` action for a suggestion.

        The command payload is taken from the suggestion's advisory payload; the
        proposed amount is carried verbatim as a ``Monetary_String`` so no
        monetary value is ever routed through a binary float (Req 4.5, 14.4).
        The aggregate id / expected version come from the payload, defaulting the
        aggregate id to the suggestion id.

        Args:
            suggestion: The ``JOURNAL_ENTRY`` suggestion being accepted.

        Returns:
            The :class:`ScopeGatedAction` to submit through the gate.
        """
        payload: dict[str, Any] = dict(suggestion.payload or {})
        # Carry the proposed amount into the command payload as a Monetary_String.
        if suggestion.proposed_amount is not None:
            payload.setdefault("amount", suggestion.proposed_amount)

        aggregate_id = payload.pop("aggregate_id", None)
        if aggregate_id is None:
            aggregate_id = str(suggestion.id)
        expected_version = int(payload.pop("expected_version", 0))

        return ScopeGatedAction(
            name=BOOK_MANUAL_JOURNAL_ENTRY,
            payload=payload,
            aggregate_id=str(aggregate_id),
            expected_version=expected_version,
        )

    @staticmethod
    def _build_chat_action(
        proposed_action: object, session_id: UUID
    ) -> ScopeGatedAction | None:
        """Build a minimal ``ScopeGatedAction`` from a chat proposal, if real.

        The chat module proposes an action by **name only** and may not carry
        the full command fields, so this constructs a conservative, minimal
        :class:`ScopeGatedAction`: only proposals naming a real state-changing
        action (a key of :data:`~finops_api.copilot.command_gate.ACTION_SCOPES`)
        produce an action; the ``"NONE"`` sentinel, an empty/blank value, or any
        unrecognized name yields ``None`` so the turn records ``NONE`` and no
        command is routed. The payload is intentionally empty (no fabricated
        monetary fields — Req 14.1) and the aggregate id is derived from the
        session so identity/scope checks remain the gate's responsibility under
        ``ctx`` (Req 9.6).

        Args:
            proposed_action: The model's ``proposed_action`` output (may be a
                non-string, ``None``, or the ``"NONE"`` sentinel).
            session_id: The chat session id, used as the action's aggregate id.

        Returns:
            A minimal :class:`ScopeGatedAction` to route through the gate, or
            ``None`` when the proposal is not an actionable command.
        """
        if not isinstance(proposed_action, str):
            return None
        name = proposed_action.strip()
        if not name or name == _CHAT_NO_ACTION:
            return None
        if name not in ACTION_SCOPES:
            return None
        return ScopeGatedAction(
            name=name,
            payload={},
            aggregate_id=str(session_id),
            expected_version=0,
        )

    @staticmethod
    def _required_scope_for_action(action: dict[str, Any]) -> str | None:
        """Derive the ``Operation_Scope`` an automation action requires (Req 7.4).

        The terminal ``action`` maps to an ``Authorized_Command_Path`` command
        when its ``"name"`` is a key of
        :data:`~finops_api.copilot.command_gate.ACTION_SCOPES`
        (``bookManualJournalEntry`` → ``ledger:write``,
        ``overrideAiReconciliation`` → ``invoice:approve``). When it maps to a
        command, the command's required scope is returned so it can be recorded
        on the definition and enforced before execution; otherwise ``None`` is
        returned (the action maps to no command).

        Args:
            action: The terminal action descriptor; an optional ``"name"`` key
                maps it to a command.

        Returns:
            The required ``Operation_Scope`` when the action maps to a command,
            else ``None``.
        """
        name = action.get("name")
        if isinstance(name, str) and name in ACTION_SCOPES:
            return ACTION_SCOPES[name]
        return None

    async def _append_audit_blocking(
        self, ctx: TenantContext, record: AIActionAuditRecord
    ) -> AIActionAuditRecord:
        """Append an audit record, blocking the action if the store is down.

        The append-only audit must succeed *before* any advisory output is
        persisted or relied upon. Any failure to record is converted into an
        :class:`AuditUnavailableError` so the caller fails closed — producing no
        advisory output and submitting no command (Req 11.1, 11.5).

        Args:
            ctx: The acting tenant context (identity derived solely from here).
            record: The audit attribution to insert.

        Returns:
            The inserted :class:`AIActionAuditRecord`.

        Raises:
            AuditUnavailableError: If the audit store cannot record the action.
        """
        try:
            return await self._audit.append_audit(ctx, record)
        except AuditUnavailableError:
            raise
        except Exception as exc:  # noqa: BLE001 - any audit failure blocks.
            raise AuditUnavailableError(ctx.tenant_id) from exc
