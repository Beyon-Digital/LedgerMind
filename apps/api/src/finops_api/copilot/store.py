"""Tenant-scoped persistence for the ``AI_Table_Set`` (AI Copilot, spec 5).

The :class:`AIRecordStore` is the single place AI records are written and read.
Every operation opens its connection through
:func:`~finops_api.db.connection_resolver.resolve_connection` for the acting
:class:`~finops_api.auth.TenantContext`, so all ``AI_Table_Set`` access resolves
within that tenant's schema and no other (Req 3.5, 13.2). Reads return only rows
resident in the acting tenant's scope (Req 4.6, 6.5, 7.2, 7.3, 11.4).

Design invariants enforced here:

* **Append-only audit (Req 11.3).** ``append_audit`` is the *only* path that
  touches ``ai_action_audit`` and it inserts exclusively — the store exposes no
  update or delete method for audit records.
* **Exact money (Req 13.3, 14.1).** Monetary values cross the boundary as
  ``Monetary_String``s and are stored in / read from ``NUMERIC(28,4)`` ⇄
  ``Decimal`` columns; no monetary value is ever routed through a binary float.
* **Round-trippable definitions (Req 7.5).** ``trigger``/``steps``/``action``
  are persisted as canonical JSONB so a persist-then-read returns an equal
  definition.
* **Acting-identity attribution (Req 11.1).** ``created_by_user_id`` /
  ``owner_user_id`` and audit ``tenant_id``/``user_id`` are derived solely from
  the validated ``TenantContext``, never from caller-supplied identity fields.

``resolve_connection`` yields a non-autocommitting connection (it is opened with
``engine.connect()``), so every mutating method commits explicitly before the
connection scope closes.
"""

from __future__ import annotations

import uuid
from decimal import Decimal
from uuid import UUID

from sqlalchemy import func, insert, select, update
from sqlalchemy.dialects.postgresql import insert as pg_insert
from sqlalchemy.ext.asyncio import AsyncEngine

from finops_api.auth import TenantContext
from finops_api.copilot.models import (
    CAPABILITY_SUGGESTION,
    RUN_STATUS_RUNNING,
    AIActionAuditRecord,
    AutomationDefinition,
    AutomationRun,
    ChatSession,
    ChatTurn,
    ProposalOutcome,
    ReconciliationProposal,
    RunStatus,
    Suggestion,
)
from finops_api.copilot.tables import (
    ai_action_audit,
    ai_automation_definitions,
    ai_automation_runs,
    ai_chat_sessions,
    ai_chat_turns,
    ai_reconciliation_proposals,
    ai_suggestions,
)
from finops_api.db.config import EngineRegistry
from finops_api.db.connection_resolver import resolve_connection

__all__ = ["AIRecordStore"]

#: Quantum for the platform's exact ``NUMERIC(28,4)`` monetary scale.
_MONETARY_QUANT = Decimal("0.0001")


def _as_uuid(value: object) -> UUID:
    """Coerce a context-supplied identifier into a :class:`uuid.UUID`.

    Args:
        value: A ``UUID`` or its string form (e.g. ``TenantContext.user_id``).

    Returns:
        The parsed :class:`uuid.UUID`.

    Raises:
        ValueError: If ``value`` is not a valid UUID.
    """
    if isinstance(value, UUID):
        return value
    return UUID(str(value))


def _money_to_decimal(value: str | None) -> Decimal | None:
    """Convert a ``Monetary_String`` to an exact ``NUMERIC(28,4)`` ``Decimal``.

    Args:
        value: A string-encoded decimal (e.g. ``"1200.0000"``) or ``None``.

    Returns:
        The quantized :class:`~decimal.Decimal`, or ``None`` when ``value`` is
        ``None``. The conversion never passes through a binary float.
    """
    if value is None:
        return None
    return Decimal(value).quantize(_MONETARY_QUANT)


def _money_to_string(value: Decimal | None) -> str | None:
    """Render a stored ``Decimal`` back to a four-digit ``Monetary_String``.

    Args:
        value: The ``NUMERIC(28,4)`` ``Decimal`` read from the database, or
            ``None``.

    Returns:
        The exact ``Monetary_String`` (e.g. ``"1200.0000"``), or ``None``.
    """
    if value is None:
        return None
    return str(value.quantize(_MONETARY_QUANT))


class AIRecordStore:
    """Tenant-scoped reader/writer for every ``AI_Table_Set`` record.

    All access is routed through the ``Connection_Resolver`` so it resolves
    within the acting tenant's schema only; the store holds the engine registry
    and the ``Global_Catalog`` engine needed to resolve a connection.

    Attributes:
        registry: The :class:`~finops_api.db.config.EngineRegistry` supplying the
            pool and silo engines.
        catalog: The ``Global_Catalog`` engine used to look up the tenant row.
    """

    def __init__(self, registry: EngineRegistry, catalog: AsyncEngine) -> None:
        self.registry = registry
        self.catalog = catalog

    # -- Suggestions (Req 4) ------------------------------------------------

    async def save_suggestion(
        self, ctx: TenantContext, suggestion: Suggestion
    ) -> Suggestion:
        """Persist an advisory ``Suggestion`` in the acting tenant's scope.

        The acting user is taken from ``ctx`` (never from the input), the
        capability is fixed to ``SUGGESTION``, and any proposed amount is stored
        as an exact ``NUMERIC(28,4)`` value.

        Args:
            ctx: The acting tenant context.
            suggestion: The advisory suggestion to persist.

        Returns:
            The persisted :class:`Suggestion` with its assigned ``id`` and acting
            ``created_by_user_id``.
        """
        suggestion_id = suggestion.id or uuid.uuid4()
        created_by = _as_uuid(ctx.user_id)
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            await conn.execute(
                insert(ai_suggestions).values(
                    id=suggestion_id,
                    capability=CAPABILITY_SUGGESTION,
                    suggestion_type=suggestion.suggestion_type,
                    created_by_user_id=created_by,
                    payload=suggestion.payload,
                    proposed_amount=_money_to_decimal(suggestion.proposed_amount),
                    status=suggestion.status,
                )
            )
            await conn.commit()
        return Suggestion(
            id=suggestion_id,
            suggestion_type=suggestion.suggestion_type,
            payload=suggestion.payload,
            proposed_amount=suggestion.proposed_amount,
            status=suggestion.status,
            created_by_user_id=created_by,
        )

    async def read_suggestions(self, ctx: TenantContext) -> list[Suggestion]:
        """Return every ``Suggestion`` resident in the acting tenant's scope.

        Args:
            ctx: The acting tenant context.

        Returns:
            The tenant's suggestions ordered by creation time (oldest first).
        """
        query = select(ai_suggestions).order_by(ai_suggestions.c.created_at)
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            rows = (await conn.execute(query)).mappings().all()
        return [self._row_to_suggestion(row) for row in rows]

    @staticmethod
    def _row_to_suggestion(row) -> Suggestion:
        """Reconstruct a :class:`Suggestion` value object from a result row."""
        return Suggestion(
            id=row["id"],
            suggestion_type=row["suggestion_type"],
            payload=row["payload"],
            proposed_amount=_money_to_string(row["proposed_amount"]),
            status=row["status"],
            created_by_user_id=row["created_by_user_id"],
            created_at=row["created_at"],
        )

    # -- Reconciliation proposals (Req 5) -----------------------------------

    async def save_proposal(
        self, ctx: TenantContext, proposal: ReconciliationProposal
    ) -> ReconciliationProposal:
        """Persist an advisory ``Reconciliation_Proposal`` in the tenant's scope.

        The row never marks a bank transaction reconciled; it records only the
        proposed pairing and its (initially ``PENDING``) outcome.

        Args:
            ctx: The acting tenant context.
            proposal: The advisory proposal to persist.

        Returns:
            The persisted :class:`ReconciliationProposal` with its assigned
            ``id`` and acting ``created_by_user_id``.
        """
        proposal_id = proposal.id or uuid.uuid4()
        created_by = _as_uuid(ctx.user_id)
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            await conn.execute(
                insert(ai_reconciliation_proposals).values(
                    id=proposal_id,
                    bank_transaction_id=proposal.bank_transaction_id,
                    matched_system_entity_id=proposal.matched_system_entity_id,
                    match_confidence=proposal.match_confidence,
                    proposed_amount=_money_to_decimal(proposal.proposed_amount),
                    created_by_user_id=created_by,
                    outcome=proposal.outcome,
                )
            )
            await conn.commit()
        return ReconciliationProposal(
            id=proposal_id,
            bank_transaction_id=proposal.bank_transaction_id,
            matched_system_entity_id=proposal.matched_system_entity_id,
            match_confidence=proposal.match_confidence,
            proposed_amount=proposal.proposed_amount,
            outcome=proposal.outcome,
            created_by_user_id=created_by,
        )

    async def read_proposal(
        self, ctx: TenantContext, proposal_id: UUID
    ) -> ReconciliationProposal:
        """Read a single ``Reconciliation_Proposal`` from the tenant's scope.

        The read is routed through the ``Connection_Resolver`` for ``ctx`` so it
        resolves only within the acting tenant's schema and never returns a
        proposal belonging to another tenant (Req 6.5-style isolation, 3.5).

        Args:
            ctx: The acting tenant context.
            proposal_id: The proposal to read.

        Returns:
            The matching :class:`ReconciliationProposal`.

        Raises:
            KeyError: If no proposal with ``proposal_id`` exists in the scope.
        """
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            row = (
                await conn.execute(
                    select(ai_reconciliation_proposals).where(
                        ai_reconciliation_proposals.c.id == proposal_id
                    )
                )
            ).mappings().one_or_none()
        if row is None:
            raise KeyError(proposal_id)
        return self._row_to_proposal(row)

    async def set_proposal_outcome(
        self, ctx: TenantContext, proposal_id: UUID, outcome: ProposalOutcome
    ) -> ReconciliationProposal:
        """Record a human's ``ACCEPTED``/``REJECTED`` outcome on a proposal.

        Args:
            ctx: The acting tenant context.
            proposal_id: The proposal to update.
            outcome: The new outcome (``ACCEPTED`` | ``REJECTED`` | ``PENDING``).

        Returns:
            The updated :class:`ReconciliationProposal` read back from the
            tenant's scope.

        Raises:
            KeyError: If no proposal with ``proposal_id`` exists in the scope.
        """
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            await conn.execute(
                update(ai_reconciliation_proposals)
                .where(ai_reconciliation_proposals.c.id == proposal_id)
                .values(outcome=outcome)
            )
            await conn.commit()
            row = (
                await conn.execute(
                    select(ai_reconciliation_proposals).where(
                        ai_reconciliation_proposals.c.id == proposal_id
                    )
                )
            ).mappings().one_or_none()
        if row is None:
            raise KeyError(proposal_id)
        return self._row_to_proposal(row)

    @staticmethod
    def _row_to_proposal(row) -> ReconciliationProposal:
        """Reconstruct a :class:`ReconciliationProposal` from a result row."""
        return ReconciliationProposal(
            id=row["id"],
            bank_transaction_id=row["bank_transaction_id"],
            matched_system_entity_id=row["matched_system_entity_id"],
            match_confidence=row["match_confidence"],
            proposed_amount=_money_to_string(row["proposed_amount"]),
            outcome=row["outcome"],
            created_by_user_id=row["created_by_user_id"],
            created_at=row["created_at"],
        )

    # -- Chat sessions / turns (Req 6) --------------------------------------

    async def save_chat_turn(
        self, ctx: TenantContext, session_id: UUID, turn: ChatTurn
    ) -> ChatTurn:
        """Persist a ``Chat_Turn`` within a tenant-scoped ``Chat_Session``.

        The owning session row is created on first use (idempotently), so a turn
        can be appended without a separate session-creation call; the session
        owner is taken from ``ctx``.

        Args:
            ctx: The acting tenant context.
            session_id: The session the turn belongs to.
            turn: The exchange to persist; ``turn.turn_index`` orders it.

        Returns:
            The persisted :class:`ChatTurn` with its assigned ``id``.
        """
        turn_id = turn.id or uuid.uuid4()
        owner = _as_uuid(ctx.user_id)
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            # Ensure the owning session exists without overwriting an existing one.
            await conn.execute(
                pg_insert(ai_chat_sessions)
                .values(id=session_id, owner_user_id=owner)
                .on_conflict_do_nothing(index_elements=[ai_chat_sessions.c.id])
            )
            await conn.execute(
                insert(ai_chat_turns).values(
                    id=turn_id,
                    session_id=session_id,
                    turn_index=turn.turn_index,
                    user_message=turn.user_message,
                    assistant_answer=turn.assistant_answer,
                    proposed_action=turn.proposed_action,
                    action_outcome=turn.action_outcome,
                )
            )
            await conn.commit()
        return ChatTurn(
            id=turn_id,
            turn_index=turn.turn_index,
            user_message=turn.user_message,
            assistant_answer=turn.assistant_answer,
            proposed_action=turn.proposed_action,
            action_outcome=turn.action_outcome,
        )

    async def read_session(
        self, ctx: TenantContext, session_id: UUID
    ) -> ChatSession:
        """Return a ``Chat_Session`` and its ordered turns from the tenant scope.

        Args:
            ctx: The acting tenant context.
            session_id: The session to read.

        Returns:
            The :class:`ChatSession` with turns ordered by ``turn_index``.

        Raises:
            KeyError: If no session with ``session_id`` exists in the scope.
        """
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            session_row = (
                await conn.execute(
                    select(ai_chat_sessions).where(
                        ai_chat_sessions.c.id == session_id
                    )
                )
            ).mappings().one_or_none()
            if session_row is None:
                raise KeyError(session_id)
            turn_rows = (
                await conn.execute(
                    select(ai_chat_turns)
                    .where(ai_chat_turns.c.session_id == session_id)
                    .order_by(ai_chat_turns.c.turn_index)
                )
            ).mappings().all()
        turns = tuple(
            ChatTurn(
                id=row["id"],
                turn_index=row["turn_index"],
                user_message=row["user_message"],
                assistant_answer=row["assistant_answer"],
                proposed_action=row["proposed_action"],
                action_outcome=row["action_outcome"],
                created_at=row["created_at"],
            )
            for row in turn_rows
        )
        return ChatSession(
            id=session_row["id"],
            owner_user_id=session_row["owner_user_id"],
            title=session_row["title"],
            turns=turns,
            created_at=session_row["created_at"],
        )

    # -- Automation definitions (Req 7) -------------------------------------

    async def save_automation(
        self, ctx: TenantContext, definition: AutomationDefinition
    ) -> AutomationDefinition:
        """Persist an ``Automation_Definition`` in the acting tenant's scope.

        ``trigger``/``steps``/``action`` are stored as canonical JSONB so a later
        read returns an equal definition (Req 7.5); ``required_scope`` is recorded
        verbatim so scope enforcement is determinable before execution (Req 7.4).

        Args:
            ctx: The acting tenant context.
            definition: The definition to persist.

        Returns:
            The persisted :class:`AutomationDefinition` with its assigned ``id``
            and owning ``owner_user_id``.
        """
        definition_id = definition.id or uuid.uuid4()
        owner = _as_uuid(ctx.user_id)
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            await conn.execute(
                insert(ai_automation_definitions).values(
                    id=definition_id,
                    owner_user_id=owner,
                    name=definition.name,
                    trigger=definition.trigger,
                    steps=definition.steps,
                    action=definition.action,
                    required_scope=definition.required_scope,
                )
            )
            await conn.commit()
        return AutomationDefinition(
            id=definition_id,
            name=definition.name,
            trigger=definition.trigger,
            steps=definition.steps,
            action=definition.action,
            required_scope=definition.required_scope,
            owner_user_id=owner,
        )

    async def read_automation(
        self, ctx: TenantContext, definition_id: UUID
    ) -> AutomationDefinition:
        """Read back a persisted ``Automation_Definition`` from the tenant scope.

        Args:
            ctx: The acting tenant context.
            definition_id: The definition to read.

        Returns:
            The :class:`AutomationDefinition` whose ``trigger``/``steps``/``action``
            equal those persisted.

        Raises:
            KeyError: If no definition with ``definition_id`` exists in the scope.
        """
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            row = (
                await conn.execute(
                    select(ai_automation_definitions).where(
                        ai_automation_definitions.c.id == definition_id
                    )
                )
            ).mappings().one_or_none()
        if row is None:
            raise KeyError(definition_id)
        return self._row_to_automation(row)

    async def list_automations(
        self, ctx: TenantContext
    ) -> list[AutomationDefinition]:
        """Return every ``Automation_Definition`` in the acting tenant's scope.

        Args:
            ctx: The acting tenant context.

        Returns:
            The tenant's definitions ordered by creation time (oldest first).
        """
        query = select(ai_automation_definitions).order_by(
            ai_automation_definitions.c.created_at
        )
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            rows = (await conn.execute(query)).mappings().all()
        return [self._row_to_automation(row) for row in rows]

    @staticmethod
    def _row_to_automation(row) -> AutomationDefinition:
        """Reconstruct an :class:`AutomationDefinition` from a result row."""
        return AutomationDefinition(
            id=row["id"],
            name=row["name"],
            trigger=row["trigger"],
            steps=row["steps"],
            action=row["action"],
            required_scope=row["required_scope"],
            owner_user_id=row["owner_user_id"],
            created_at=row["created_at"],
        )

    # -- Automation runs (Req 8) --------------------------------------------

    async def create_run(
        self, ctx: TenantContext, definition_id: UUID
    ) -> AutomationRun:
        """Create an in-flight ``Automation_Run`` in the owning tenant's scope.

        The run starts in the non-terminal ``RUNNING`` status; a later
        :meth:`finalize_run` sets exactly one terminal status (Req 8.2).

        Args:
            ctx: The owning tenant context.
            definition_id: The definition being executed.

        Returns:
            The created :class:`AutomationRun` with its assigned ``id`` and
            ``started_at``.
        """
        run_id = uuid.uuid4()
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            await conn.execute(
                insert(ai_automation_runs).values(
                    id=run_id,
                    definition_id=definition_id,
                    status=RUN_STATUS_RUNNING,
                )
            )
            await conn.commit()
            row = (
                await conn.execute(
                    select(ai_automation_runs).where(
                        ai_automation_runs.c.id == run_id
                    )
                )
            ).mappings().one()
        return self._row_to_run(row)

    async def finalize_run(
        self,
        ctx: TenantContext,
        run_id: UUID,
        status: RunStatus,
        submitted_action_ref: UUID | None = None,
    ) -> AutomationRun:
        """Set a run's terminal status and finish time.

        Args:
            ctx: The owning tenant context.
            run_id: The run to finalize.
            status: The terminal status (``SUCCEEDED`` | ``FAILED`` | ``BLOCKED``).
            submitted_action_ref: An optional reference to a command submission.

        Returns:
            The finalized :class:`AutomationRun` read back from the tenant scope.

        Raises:
            KeyError: If no run with ``run_id`` exists in the scope.
        """
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            await conn.execute(
                update(ai_automation_runs)
                .where(ai_automation_runs.c.id == run_id)
                .values(
                    status=status,
                    submitted_action_ref=submitted_action_ref,
                    finished_at=func.now(),
                )
            )
            await conn.commit()
            row = (
                await conn.execute(
                    select(ai_automation_runs).where(
                        ai_automation_runs.c.id == run_id
                    )
                )
            ).mappings().one_or_none()
        if row is None:
            raise KeyError(run_id)
        return self._row_to_run(row)

    @staticmethod
    def _row_to_run(row) -> AutomationRun:
        """Reconstruct an :class:`AutomationRun` from a result row."""
        return AutomationRun(
            id=row["id"],
            definition_id=row["definition_id"],
            status=row["status"],
            submitted_action_ref=row["submitted_action_ref"],
            started_at=row["started_at"],
            finished_at=row["finished_at"],
        )

    # -- Append-only audit (Req 11) -----------------------------------------

    async def append_audit(
        self, ctx: TenantContext, record: AIActionAuditRecord
    ) -> AIActionAuditRecord:
        """Insert an append-only ``AI_Action_Audit_Record`` (Req 11.3).

        This is the **only** method that touches ``ai_action_audit``: there is no
        update or delete path. ``tenant_id`` and ``user_id`` are derived solely
        from ``ctx`` so the action is attributed to the acting identity, never to
        a caller-supplied field (Req 11.1, 9.6).

        Args:
            ctx: The acting tenant context.
            record: The audit attribution to insert. Its ``capability``,
                ``action_kind``, ``operation_ref``, and ``lm_invocation_ref`` are
                persisted; identity fields are overridden from ``ctx``.

        Returns:
            The inserted :class:`AIActionAuditRecord` with its assigned ``id`` and
            acting identity.
        """
        record_id = record.id or uuid.uuid4()
        tenant_id = _as_uuid(ctx.tenant_id)
        user_id = _as_uuid(ctx.user_id)
        async with resolve_connection(self.registry, self.catalog, ctx) as conn:
            await conn.execute(
                insert(ai_action_audit).values(
                    id=record_id,
                    tenant_id=tenant_id,
                    user_id=user_id,
                    capability=record.capability,
                    action_kind=record.action_kind,
                    operation_ref=record.operation_ref,
                    lm_invocation_ref=record.lm_invocation_ref,
                )
            )
            await conn.commit()
        return AIActionAuditRecord(
            id=record_id,
            tenant_id=tenant_id,
            user_id=user_id,
            capability=record.capability,
            action_kind=record.action_kind,
            operation_ref=record.operation_ref,
            lm_invocation_ref=record.lm_invocation_ref,
        )
