"""Copilot GraphQL operations added to the existing Strawberry schema (spec 5).

This module is **Component 9** of the AI Copilot design: it wires the
:class:`~finops_api.copilot.engine.CopilotEngine` into the live GraphQL perimeter
so nothing in the subsystem is orphaned. It adds ten authenticated Query/Mutation
fields — ``copilotSuggest``, ``copilotAcceptSuggestion``,
``copilotProposeReconciliation``, ``copilotAcceptReconciliation``,
``copilotRejectReconciliation``, ``copilotChat``, ``copilotCreateAutomation``,
``copilotSuggestions``, ``copilotChatSession``, and ``copilotAutomations`` — that
are merged onto the existing ``Query``/``Mutation`` types assembled in
:mod:`finops_api.graphql_schema`.

Cross-cutting invariants enforced here (mirroring the rest of the perimeter):

* **Perimeter reuse / BOLA (Req 6.6).** Every field is guarded by the existing
  :class:`~finops_api.graphql_schema.TenantContextRequired` permission, which
  runs *before* the resolver: it rejects the operation when the ``Auth_Guard``
  resolved no :class:`~finops_api.auth.TenantContext` and when the supplied
  ``tenantId`` does not equal the resolved context's ``tenant_id``. The acting
  ``TenantContext`` is read from the request context via the existing
  :func:`~finops_api.graphql_schema._tenant_context_from_info` helper — never
  from a client- or model-supplied identity field (Req 9.6).
* **Advisory-only with a single mutation gate.** The resolvers delegate to the
  :class:`CopilotEngine`, which produces advisory records and routes every
  ledger effect through the single ``CommandGate``; this module performs no
  ledger write of its own.
* **Exact-decimal money (Req 14.1).** Every monetary field is rendered as a
  ``Monetary_String`` (a string-encoded decimal, e.g. ``"1200.0000"``), never a
  binary float — consistent with the spec-3 ``String`` money convention. The
  engine already carries ``proposed_amount`` as a ``Monetary_String``; the
  advisory ``match_confidence`` (a ``NUMERIC(5,4)`` score, not money) is
  rendered as a string too so no ``Decimal`` is serialized as a float.
* **Unchanged ``/ws/chat`` contract (Req 6.6).** Chat is served here through a
  dedicated authenticated GraphQL mutation; the existing ``/ws/chat``
  human-messaging WebSocket contract is left untouched.

The :class:`CopilotEngine` is constructed lazily by :func:`get_engine` from the
existing ``db`` engine registry the first time a copilot field is resolved, so
importing this module (and assembling the schema) never opens a database
connection or requires the ``LM_Backend`` to be configured. The ``LM_Backend``
is bound from the environment on first use when configured, and quietly skipped
when it is not, keeping LM configuration out of the import/hot path. ``get_engine``
is the single construction seam, so tests can substitute an engine backed by a
``Mock_LM`` and a stubbed command path by overriding it.
"""

from __future__ import annotations

import uuid
from datetime import datetime, timezone

import strawberry
from strawberry.scalars import JSON

from ..auth import TenantContext
from ..graphql_schema import (
    ReconciliationStatus,
    TenantContextRequired,
    TransactionStatus,
    _tenant_context_from_info,
)
from .command_gate import ACTION_SCOPES, CommandGate, GateResult
from .engine import (
    AutomationDefinitionInput,
    CopilotEngine,
    ProposeReconciliationRequest,
    SuggestionRequest,
)
from .lm_config import configure_lm, load_lm_settings
from .models import (
    AutomationDefinition,
    ChatSession,
    ChatTurn,
    ReconciliationProposal,
    Suggestion,
)
from .store import AIRecordStore

__all__ = [
    "SuggestionType",
    "ReconciliationProposalType",
    "ChatTurnType",
    "ChatSessionType",
    "AutomationDefinitionType",
    "CopilotSuggestInput",
    "ReconciliationCandidateInput",
    "CopilotProposeReconciliationInput",
    "CopilotCreateAutomationInput",
    "CopilotQuery",
    "CopilotMutation",
    "get_engine",
    "build_engine",
    "reset_engine",
]


# --------------------------------------------------------------------------- #
# Engine construction seam
# --------------------------------------------------------------------------- #
#: Lazily constructed process-wide engine. Built on first use so importing this
#: module never opens a database connection or requires LM configuration.
_ENGINE: CopilotEngine | None = None


def build_engine() -> CopilotEngine:
    """Construct a :class:`CopilotEngine` from the existing ``db`` engine registry.

    Builds the engine the same way the rest of ``apps/api`` accesses persistence:
    through :func:`finops_api.db.config.build_registry`, which reads every
    connection parameter from the environment fail-fast. The ``Global_Catalog``
    engine doubles as the catalog passed to the grounding builder/store, the
    tenant-scoped :class:`AIRecordStore` and the single :class:`CommandGate` are
    wired on top, and the ``LM_Backend`` is bound from the environment when
    configured (skipped otherwise so LM configuration stays out of the hot path).

    Returns:
        A ready :class:`CopilotEngine` whose collaborators (grounding builder,
        store, gate, and modules) reach tenant data only through the resolver
        and route every ledger effect through the gate.

    Raises:
        finops_api.db.errors.PersistenceConfigError: If a required database
            connection variable is missing/empty.
    """
    # Imported lazily so module import (and schema assembly) never touches the
    # database configuration.
    from ..db.config import build_registry

    registry = build_registry()
    catalog = registry.global_catalog_engine
    store = AIRecordStore(registry, catalog)
    gate = CommandGate(store)

    # Bind the LM_Backend from the environment only when configured; a missing
    # configuration leaves the engine usable (e.g. under a test-injected
    # Mock_LM) without raising at startup (Req 1.4, 1.5).
    lm_configured = False
    try:
        configure_lm(load_lm_settings())
        lm_configured = True
    except Exception:  # noqa: BLE001 - absent/invalid LM config is non-fatal here.
        lm_configured = False

    return CopilotEngine(
        registry,
        catalog,
        store=store,
        gate=gate,
        lm_configured=lm_configured,
    )


def get_engine() -> CopilotEngine:
    """Return the process-wide :class:`CopilotEngine`, building it on first use.

    This is the single construction seam the resolvers depend on; tests can
    monkeypatch it (or call :func:`reset_engine` after setting a fake) to supply
    an engine backed by a ``Mock_LM`` and a stubbed command path.

    Returns:
        The shared :class:`CopilotEngine` instance.
    """
    global _ENGINE
    if _ENGINE is None:
        _ENGINE = build_engine()
    return _ENGINE


def reset_engine(engine: CopilotEngine | None = None) -> None:
    """Replace (or clear) the cached engine — primarily a test seam.

    Args:
        engine: The engine to install as the process-wide instance, or ``None``
            to clear the cache so the next :func:`get_engine` rebuilds.
    """
    global _ENGINE
    _ENGINE = engine


def _require_ctx(info: strawberry.Info) -> TenantContext:
    """Return the acting :class:`TenantContext`, asserting the guard ran.

    The :class:`TenantContextRequired` permission has already verified a context
    is present and its ``tenantId`` matches before any resolver body runs, so a
    missing context here is an invariant violation rather than an auth outcome.

    Args:
        info: The Strawberry resolver info carrying the request context.

    Returns:
        The acting :class:`TenantContext` resolved by the ``Auth_Guard``.
    """
    ctx = _tenant_context_from_info(info)
    if ctx is None:  # pragma: no cover - guarded by TenantContextRequired
        raise RuntimeError("copilot resolver invoked without a TenantContext")
    return ctx


# --------------------------------------------------------------------------- #
# Output types — monetary fields rendered as Monetary_String (Req 14.1)
# --------------------------------------------------------------------------- #
@strawberry.type
class SuggestionType:
    """An advisory :class:`Suggestion`; ``proposedAmount`` is a Monetary_String."""

    id: strawberry.ID
    suggestion_type: str
    payload: JSON
    proposed_amount: str | None  # Monetary_String — never a float
    status: str

    @classmethod
    def from_model(cls, model: Suggestion) -> "SuggestionType":
        """Map an engine :class:`Suggestion` onto its GraphQL shape."""
        return cls(
            id=strawberry.ID(str(model.id)),
            suggestion_type=model.suggestion_type,
            payload=model.payload,
            proposed_amount=model.proposed_amount,
            status=model.status,
        )


@strawberry.type
class ReconciliationProposalType:
    """An advisory :class:`ReconciliationProposal`.

    ``proposedAmount`` is a Monetary_String; ``matchConfidence`` is the advisory
    ``NUMERIC(5,4)`` score rendered as a string so no ``Decimal`` is serialized
    through a binary float.
    """

    id: strawberry.ID
    bank_transaction_id: strawberry.ID
    matched_system_entity_id: strawberry.ID
    match_confidence: str
    proposed_amount: str | None  # Monetary_String — never a float
    outcome: str

    @classmethod
    def from_model(
        cls, model: ReconciliationProposal
    ) -> "ReconciliationProposalType":
        """Map an engine :class:`ReconciliationProposal` onto its GraphQL shape."""
        return cls(
            id=strawberry.ID(str(model.id)),
            bank_transaction_id=strawberry.ID(str(model.bank_transaction_id)),
            matched_system_entity_id=strawberry.ID(
                str(model.matched_system_entity_id)
            ),
            # Advisory score (not money); stringified for exact, float-free transport.
            match_confidence=str(model.match_confidence),
            proposed_amount=model.proposed_amount,
            outcome=model.outcome,
        )


@strawberry.type
class ChatTurnType:
    """One persisted :class:`ChatTurn` of a tenant-scoped chat session."""

    id: strawberry.ID | None
    turn_index: int
    user_message: str
    assistant_answer: str
    proposed_action: str | None
    action_outcome: str | None

    @classmethod
    def from_model(cls, model: ChatTurn) -> "ChatTurnType":
        """Map an engine :class:`ChatTurn` onto its GraphQL shape."""
        return cls(
            id=strawberry.ID(str(model.id)) if model.id is not None else None,
            turn_index=model.turn_index,
            user_message=model.user_message,
            assistant_answer=model.assistant_answer,
            proposed_action=model.proposed_action,
            action_outcome=model.action_outcome,
        )


@strawberry.type
class ChatSessionType:
    """A tenant-scoped :class:`ChatSession` with its ordered turns."""

    id: strawberry.ID
    owner_user_id: strawberry.ID | None
    title: str | None
    turns: list[ChatTurnType]

    @classmethod
    def from_model(cls, model: ChatSession) -> "ChatSessionType":
        """Map an engine :class:`ChatSession` onto its GraphQL shape."""
        return cls(
            id=strawberry.ID(str(model.id)),
            owner_user_id=(
                strawberry.ID(str(model.owner_user_id))
                if model.owner_user_id is not None
                else None
            ),
            title=model.title,
            turns=[ChatTurnType.from_model(turn) for turn in model.turns],
        )


@strawberry.type
class AutomationDefinitionType:
    """A persisted :class:`AutomationDefinition` (trigger, steps, action)."""

    id: strawberry.ID | None
    name: str
    trigger: JSON
    steps: JSON
    action: JSON
    required_scope: str | None

    @classmethod
    def from_model(cls, model: AutomationDefinition) -> "AutomationDefinitionType":
        """Map an engine :class:`AutomationDefinition` onto its GraphQL shape."""
        return cls(
            id=strawberry.ID(str(model.id)) if model.id is not None else None,
            name=model.name,
            trigger=model.trigger,
            steps=model.steps,
            action=model.action,
            required_scope=model.required_scope,
        )


# --------------------------------------------------------------------------- #
# Input types — monetary fields are String (Monetary_String)
# --------------------------------------------------------------------------- #
@strawberry.input
class CopilotSuggestInput:
    """Input for ``copilotSuggest`` mirroring :class:`SuggestionRequest`.

    ``transactionText`` is UNTRUSTED free text supplied to the engine strictly as
    a declared data field; ``proposedAmount`` (when present) is a
    Monetary_String, never a float.
    """

    transaction_text: str
    suggestion_type: str = "CATEGORIZATION"
    proposed_amount: str | None = None
    payload: JSON | None = None
    aggregate_id: str | None = None
    expected_version: int = 0


@strawberry.input
class ReconciliationCandidateInput:
    """A candidate system entity scored against a bank line."""

    system_entity_id: uuid.UUID
    description: str


@strawberry.input
class CopilotProposeReconciliationInput:
    """Input for ``copilotProposeReconciliation``.

    ``bankTransaction`` is UNTRUSTED free text supplied to the engine strictly as
    a declared data field; ``proposedAmount`` (when present) is a
    Monetary_String, never a float.
    """

    bank_transaction_id: uuid.UUID
    bank_transaction: str
    candidates: list[ReconciliationCandidateInput]
    proposed_amount: str | None = None


@strawberry.input
class CopilotCreateAutomationInput:
    """Input for ``copilotCreateAutomation`` mirroring :class:`AutomationDefinitionInput`."""

    name: str
    trigger: JSON
    steps: JSON
    action: JSON


# --------------------------------------------------------------------------- #
# GateResult → perimeter status mapping
# --------------------------------------------------------------------------- #
def _now_iso() -> str:
    """Return the current UTC time as an ISO-8601 string."""
    return datetime.now(timezone.utc).isoformat()


def _transaction_status_from_gate(result: GateResult, required_scope: str) -> TransactionStatus:
    """Map a :class:`GateResult` onto a :class:`TransactionStatus`.

    A denied gate result (a required scope absent from the acting context)
    surfaces as ``success = False`` with an explanatory ``error_details`` and no
    ledger effect; a submitted result maps the forwarded
    :class:`~finops_api.ledger_client.LedgerCommitResult`.
    """
    if not result.submitted:
        return TransactionStatus(
            success=False,
            aggregate_version=0,
            error_details=(
                f"Authorization denied: missing required scope {required_scope!r}"
            ),
        )
    status = result.status
    return TransactionStatus(
        success=bool(getattr(status, "success", False)),
        aggregate_version=int(getattr(status, "aggregate_version", 0)),
        error_details=getattr(status, "error_details", None),
    )


def _reconciliation_status_from_gate(result: GateResult) -> ReconciliationStatus:
    """Map a :class:`GateResult` onto a :class:`ReconciliationStatus`.

    A denied gate result surfaces as ``success = False``; a submitted result
    reflects the override forwarder's success.
    """
    if not result.submitted:
        return ReconciliationStatus(success=False, reconciled_at=_now_iso())
    status = result.status
    return ReconciliationStatus(
        success=bool(getattr(status, "success", False)),
        reconciled_at=_now_iso(),
    )


# --------------------------------------------------------------------------- #
# Copilot Query / Mutation fields (merged onto the existing schema types)
# --------------------------------------------------------------------------- #
@strawberry.type
class CopilotQuery:
    """The copilot ``Query`` fields, merged onto the existing ``Query`` type.

    Every field accepts a ``tenantId`` and is guarded by
    :class:`TenantContextRequired`, so a resolver only runs once the request is
    authenticated and its ``tenantId`` matches the resolved tenant context
    (Req 6.6).
    """

    @strawberry.field(permission_classes=[TenantContextRequired])
    async def copilot_suggestions(
        self, info: strawberry.Info, tenant_id: strawberry.ID
    ) -> list[SuggestionType]:
        """Return every advisory suggestion resident in the acting tenant's scope."""
        ctx = _require_ctx(info)
        suggestions = await get_engine().list_suggestions(ctx)
        return [SuggestionType.from_model(item) for item in suggestions]

    @strawberry.field(permission_classes=[TenantContextRequired])
    async def copilot_chat_session(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        session_id: uuid.UUID,
    ) -> ChatSessionType | None:
        """Return a chat session resident in the acting tenant's scope, or ``None``."""
        ctx = _require_ctx(info)
        try:
            session = await get_engine().get_session(ctx, session_id)
        except KeyError:
            return None
        return ChatSessionType.from_model(session)

    @strawberry.field(permission_classes=[TenantContextRequired])
    async def copilot_automations(
        self, info: strawberry.Info, tenant_id: strawberry.ID
    ) -> list[AutomationDefinitionType]:
        """Return every automation definition resident in the acting tenant's scope."""
        ctx = _require_ctx(info)
        definitions = await get_engine().list_automations(ctx)
        return [AutomationDefinitionType.from_model(item) for item in definitions]


@strawberry.type
class CopilotMutation:
    """The copilot ``Mutation`` fields, merged onto the existing ``Mutation`` type.

    Every field accepts a ``tenantId`` and is guarded by
    :class:`TenantContextRequired`. The acting identity is read solely from the
    resolved :class:`TenantContext` (Req 9.6); each field delegates to the
    :class:`CopilotEngine`, which routes any ledger effect through the single
    :class:`CommandGate`. Monetary fields are rendered as Monetary_Strings
    (Req 14.1).
    """

    @strawberry.mutation(permission_classes=[TenantContextRequired])
    async def copilot_suggest(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        input: CopilotSuggestInput,
    ) -> SuggestionType:
        """Produce and persist an advisory suggestion for the acting tenant."""
        ctx = _require_ctx(info)
        request = SuggestionRequest(
            transaction_text=input.transaction_text,
            suggestion_type=input.suggestion_type,
            proposed_amount=input.proposed_amount,
            payload=dict(input.payload) if input.payload else {},
            aggregate_id=input.aggregate_id,
            expected_version=input.expected_version,
        )
        suggestion = await get_engine().suggest(ctx, request)
        return SuggestionType.from_model(suggestion)

    @strawberry.mutation(permission_classes=[TenantContextRequired])
    async def copilot_accept_suggestion(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        suggestion_id: uuid.UUID,
    ) -> TransactionStatus:
        """Accept a journal-entry suggestion through the single mutation gate.

        Routes a ``bookManualJournalEntry`` action under the accepting context;
        the gate enforces ``ledger:write`` and a context lacking it is denied
        before submission with no ledger write (Req 4.4, 9.4).
        """
        ctx = _require_ctx(info)
        result = await get_engine().accept_suggestion(ctx, suggestion_id)
        return _transaction_status_from_gate(
            result, ACTION_SCOPES["bookManualJournalEntry"]
        )

    @strawberry.mutation(permission_classes=[TenantContextRequired])
    async def copilot_propose_reconciliation(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        input: CopilotProposeReconciliationInput,
    ) -> ReconciliationProposalType:
        """Produce and persist an advisory reconciliation proposal."""
        ctx = _require_ctx(info)
        request = ProposeReconciliationRequest(
            bank_transaction_id=input.bank_transaction_id,
            bank_transaction=input.bank_transaction,
            candidates=[
                (candidate.system_entity_id, candidate.description)
                for candidate in input.candidates
            ],
            proposed_amount=input.proposed_amount,
        )
        proposal = await get_engine().propose_reconciliation(ctx, request)
        return ReconciliationProposalType.from_model(proposal)

    @strawberry.mutation(permission_classes=[TenantContextRequired])
    async def copilot_accept_reconciliation(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        proposal_id: uuid.UUID,
        override_reason: str,
    ) -> ReconciliationStatus:
        """Accept a reconciliation proposal through the ``overrideAiReconciliation`` path.

        The gate enforces ``invoice:approve``; a context lacking it is denied
        before submission and nothing is marked reconciled (Req 5.3, 5.4, 9.5).
        """
        ctx = _require_ctx(info)
        result = await get_engine().accept_reconciliation(
            ctx, proposal_id, override_reason
        )
        return _reconciliation_status_from_gate(result)

    @strawberry.mutation(permission_classes=[TenantContextRequired])
    async def copilot_reject_reconciliation(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        proposal_id: uuid.UUID,
    ) -> ReconciliationProposalType:
        """Record a human rejection of a proposal with no command submission (Req 5.5)."""
        ctx = _require_ctx(info)
        proposal = await get_engine().reject_reconciliation(ctx, proposal_id)
        return ReconciliationProposalType.from_model(proposal)

    @strawberry.mutation(permission_classes=[TenantContextRequired])
    async def copilot_chat(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        message: str,
        session_id: uuid.UUID | None = None,
    ) -> ChatTurnType:
        """Produce, audit, and persist a chat turn for the acting tenant.

        Served through this dedicated authenticated mutation; the existing
        ``/ws/chat`` human-messaging contract is unchanged (Req 6.6).
        """
        ctx = _require_ctx(info)
        turn = await get_engine().chat(ctx, session_id, message)
        return ChatTurnType.from_model(turn)

    @strawberry.mutation(permission_classes=[TenantContextRequired])
    async def copilot_create_automation(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        input: CopilotCreateAutomationInput,
    ) -> AutomationDefinitionType:
        """Persist an automation definition in the acting tenant's scope."""
        ctx = _require_ctx(info)
        definition = AutomationDefinitionInput(
            name=input.name,
            trigger=dict(input.trigger) if input.trigger else {},
            steps=list(input.steps) if input.steps else [],
            action=dict(input.action) if input.action else {},
        )
        created = await get_engine().create_automation(ctx, definition)
        return AutomationDefinitionType.from_model(created)
