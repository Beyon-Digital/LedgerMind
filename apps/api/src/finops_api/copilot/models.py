"""Boundary value objects for the AI Copilot (DSPy) subsystem.

These frozen dataclasses are the in-process shapes the ``Copilot_Engine`` and the
:class:`~finops_api.copilot.store.AIRecordStore` exchange. They mirror the
``AI_Table_Set`` rows defined in :mod:`finops_api.copilot.tables` while keeping
the persistence concerns (schema routing, JSONB encoding, ``NUMERIC(28,4)`` ⇄
``Decimal`` conversion) inside the store.

Money rule (Req 14.1, 14.4): every monetary value crosses this boundary as a
``Monetary_String`` (an exact, string-encoded decimal such as ``"1200.0000"``)
— **never** an IEEE-754 binary float. The store converts to/from the database's
exact ``NUMERIC(28,4)`` ``Decimal`` columns. The reconciliation
``match_confidence`` is an advisory score (not money) and is carried as a
``Decimal``.

The string-literal status/outcome aliases below name the exact terminal values
the design assigns to each record, so the store and engine reference them by a
single shared definition.
"""

from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime
from decimal import Decimal
from typing import Literal
from uuid import UUID

__all__ = [
    "SuggestionStatus",
    "ProposalOutcome",
    "RunStatus",
    "TerminalRunStatus",
    "ChatActionOutcome",
    "Capability",
    "ActionKind",
    "CAPABILITY_SUGGESTION",
    "CAPABILITY_RECONCILIATION",
    "CAPABILITY_CHAT",
    "CAPABILITY_AUTOMATION_STEP",
    "ACTION_KIND_PRODUCED",
    "ACTION_KIND_COMMAND_SUBMITTED",
    "RUN_STATUS_RUNNING",
    "RUN_STATUS_SUCCEEDED",
    "RUN_STATUS_FAILED",
    "RUN_STATUS_BLOCKED",
    "Suggestion",
    "ReconciliationProposal",
    "ScopeGatedAction",
    "ChatTurn",
    "ChatSession",
    "AutomationDefinition",
    "AutomationRun",
    "AIActionAuditRecord",
]

# --- String-literal status / outcome vocabularies -------------------------

#: A ``Suggestion``'s review status.
SuggestionStatus = Literal["PENDING", "ACCEPTED", "REJECTED"]
#: A ``Reconciliation_Proposal``'s review outcome.
ProposalOutcome = Literal["PENDING", "ACCEPTED", "REJECTED"]
#: A terminal ``Automation_Run`` status (Req 8.2).
TerminalRunStatus = Literal["SUCCEEDED", "FAILED", "BLOCKED"]
#: An ``Automation_Run`` status, including the non-terminal in-flight value.
RunStatus = Literal["RUNNING", "SUCCEEDED", "FAILED", "BLOCKED"]
#: The action outcome recorded on a ``Chat_Turn``.
ChatActionOutcome = Literal["SUBMITTED", "AUTHORIZATION_DENIED", "NONE"]
#: The capability that produced an audited action.
Capability = Literal["SUGGESTION", "RECONCILIATION", "CHAT", "AUTOMATION_STEP"]
#: The kind of audited action.
ActionKind = Literal["PRODUCED", "COMMAND_SUBMITTED"]

CAPABILITY_SUGGESTION: Capability = "SUGGESTION"
CAPABILITY_RECONCILIATION: Capability = "RECONCILIATION"
CAPABILITY_CHAT: Capability = "CHAT"
CAPABILITY_AUTOMATION_STEP: Capability = "AUTOMATION_STEP"

ACTION_KIND_PRODUCED: ActionKind = "PRODUCED"
ACTION_KIND_COMMAND_SUBMITTED: ActionKind = "COMMAND_SUBMITTED"

#: Non-terminal status a run carries between creation and finalization.
RUN_STATUS_RUNNING: RunStatus = "RUNNING"
RUN_STATUS_SUCCEEDED: TerminalRunStatus = "SUCCEEDED"
RUN_STATUS_FAILED: TerminalRunStatus = "FAILED"
RUN_STATUS_BLOCKED: TerminalRunStatus = "BLOCKED"


# --- Advisory records ------------------------------------------------------


@dataclass(frozen=True)
class Suggestion:
    """An advisory copilot output recorded for human review (Req 4).

    A ``Suggestion`` is never applied to the ledger directly; acceptance of a
    journal-entry suggestion is enacted only through the ``Authorized_Command_Path``.

    Attributes:
        suggestion_type: ``CATEGORIZATION`` | ``JOURNAL_ENTRY`` |
            ``ACCOUNT_MAPPING`` | ``ANOMALY``.
        payload: Advisory content; any monetary fields are string-encoded.
        proposed_amount: The proposed amount as a ``Monetary_String``, or
            ``None`` when the suggestion proposes no amount.
        status: The review status (``PENDING`` | ``ACCEPTED`` | ``REJECTED``).
        id: The record identifier; assigned by the store on save when ``None``.
        created_by_user_id: The acting user, set by the store from the context.
        created_at: The persistence timestamp, populated on read.
    """

    suggestion_type: str
    payload: dict
    proposed_amount: str | None
    status: SuggestionStatus = "PENDING"
    id: UUID | None = None
    created_by_user_id: UUID | None = None
    created_at: datetime | None = None


@dataclass(frozen=True)
class ReconciliationProposal:
    """An advisory bank↔system match recorded for human review (Req 5).

    The proposal row never marks a bank transaction reconciled; an ``ACCEPTED``
    outcome is recorded only after a successful ``overrideAiReconciliation``
    submission through the ``Authorized_Command_Path``.

    Attributes:
        bank_transaction_id: The unreconciled bank line.
        matched_system_entity_id: The candidate matched system entity.
        match_confidence: Advisory confidence score (``NUMERIC(5,4)``), not money.
        proposed_amount: The carried amount as a ``Monetary_String``, or ``None``.
        outcome: ``PENDING`` | ``ACCEPTED`` | ``REJECTED``.
        id: The record identifier; assigned by the store on save when ``None``.
        created_by_user_id: The acting user, set by the store from the context.
        created_at: The persistence timestamp, populated on read.
    """

    bank_transaction_id: UUID
    matched_system_entity_id: UUID
    match_confidence: Decimal
    proposed_amount: str | None
    outcome: ProposalOutcome = "PENDING"
    id: UUID | None = None
    created_by_user_id: UUID | None = None
    created_at: datetime | None = None


@dataclass(frozen=True)
class ScopeGatedAction:
    """A copilot-initiated action routed through the ``Authorized_Command_Path``.

    Attributes:
        name: ``bookManualJournalEntry`` | ``overrideAiReconciliation``.
        payload: The command payload; monetary fields are ``Monetary_String``s.
        aggregate_id: The target aggregate identifier.
        expected_version: The optimistic-concurrency expected version.
    """

    name: str
    payload: dict
    aggregate_id: str
    expected_version: int


@dataclass(frozen=True)
class ChatTurn:
    """One ordered user-message-and-copilot-answer exchange (Req 6).

    Attributes:
        turn_index: The stable per-session ordering index.
        user_message: Untrusted tenant-supplied text (treated as data).
        assistant_answer: The copilot's advisory answer text.
        proposed_action: A state-changing action name proposed by the turn, or
            ``None``.
        action_outcome: ``SUBMITTED`` | ``AUTHORIZATION_DENIED`` | ``NONE``.
        id: The record identifier; assigned by the store on save when ``None``.
        created_at: The persistence timestamp, populated on read.
    """

    turn_index: int
    user_message: str
    assistant_answer: str
    proposed_action: str | None = None
    action_outcome: ChatActionOutcome | None = None
    id: UUID | None = None
    created_at: datetime | None = None


@dataclass(frozen=True)
class ChatSession:
    """A persisted, tenant-scoped conversational thread (Req 6).

    Attributes:
        id: The session identifier.
        owner_user_id: The user that owns the session.
        title: An optional human-readable title.
        turns: The ordered turns of the session.
        created_at: The persistence timestamp, populated on read.
    """

    id: UUID
    owner_user_id: UUID | None = None
    title: str | None = None
    turns: tuple[ChatTurn, ...] = ()
    created_at: datetime | None = None


@dataclass(frozen=True)
class AutomationDefinition:
    """A persisted reusable workflow definition (Req 7).

    ``trigger``, ``steps``, and ``action`` are stored as canonical JSONB so a
    persist-then-read round-trip returns an equal definition (Req 7.5).

    Attributes:
        name: The definition name.
        trigger: The trigger specification.
        steps: The ordered list of ``DSPy_Module`` step descriptors.
        action: The terminal action descriptor (may map to a command).
        required_scope: The ``Operation_Scope`` the action requires, recorded
            when the action maps to a command (Req 7.4), else ``None``.
        id: The record identifier; assigned by the store on save when ``None``.
        owner_user_id: The owning user, set by the store from the context.
        created_at: The persistence timestamp, populated on read.
    """

    name: str
    trigger: dict
    steps: list
    action: dict
    required_scope: str | None = None
    id: UUID | None = None
    owner_user_id: UUID | None = None
    created_at: datetime | None = None


@dataclass(frozen=True)
class AutomationRun:
    """A record of a single execution of an ``Automation_Definition`` (Req 8).

    Attributes:
        id: The run identifier.
        definition_id: The executed definition.
        status: ``RUNNING`` before finalization; exactly one of ``SUCCEEDED`` |
            ``FAILED`` | ``BLOCKED`` at completion (Req 8.2).
        submitted_action_ref: A reference to a command submission, if any.
        started_at: The run start timestamp, populated on read.
        finished_at: The run completion timestamp, populated on finalize/read.
    """

    id: UUID
    definition_id: UUID
    status: RunStatus = RUN_STATUS_RUNNING
    submitted_action_ref: UUID | None = None
    started_at: datetime | None = None
    finished_at: datetime | None = None


@dataclass(frozen=True)
class AIActionAuditRecord:
    """An append-only attribution of a copilot-initiated action (Req 11).

    Carries no credential values and no full prompt/completion text:
    ``lm_invocation_ref`` holds a correlation id only (Req 12.2, 12.3).

    Attributes:
        capability: ``SUGGESTION`` | ``RECONCILIATION`` | ``CHAT`` |
            ``AUTOMATION_STEP``.
        action_kind: ``PRODUCED`` | ``COMMAND_SUBMITTED``.
        operation_ref: The command name when ``action_kind`` is
            ``COMMAND_SUBMITTED``, else ``None``.
        lm_invocation_ref: A correlation id for the LM call, never the
            prompt/completion text.
        id: The record identifier; assigned by the store on save when ``None``.
        tenant_id: The acting tenant, set by the store from the context.
        user_id: The acting user, set by the store from the context.
        created_at: The persistence timestamp, populated on read.
    """

    capability: Capability
    action_kind: ActionKind
    operation_ref: str | None = None
    lm_invocation_ref: str | None = None
    id: UUID | None = None
    tenant_id: UUID | None = None
    user_id: UUID | None = None
    created_at: datetime | None = None
