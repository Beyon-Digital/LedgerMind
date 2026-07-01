"""Property test for fail-closed behavior on grounding/audit unavailability.

# Feature: ai-copilot-dspy, Property 14: The copilot fails closed when grounding or audit is unavailable

This property test (Hypothesis, >=100 iterations) covers the design's
**Property 14**: for any copilot request, if the ``Connection_Resolver`` fails
to return a connection (so grounding cannot be assembled) **or** the audit store
is unavailable when an action would be recorded, the request **fails
immediately, produces no advisory output, and submits no command** (Req 3.6,
11.5).

The property is exercised against fault injectors for determinism, as the task
permits ("DB-backed (with fault injectors)"; "prefer fault injectors for
determinism"). The acting :class:`~finops_api.copilot.engine.CopilotEngine` is
driven with:

* a ``grounding_fn`` that either succeeds (returning a fixed, network-free
  :class:`~finops_api.copilot.grounding.GroundingContext`) or raises
  :class:`~finops_api.copilot.errors.GroundingUnavailableError` to model a
  resolver failure;
* a fault-injecting fake store whose ``append_audit`` either records the audit
  or raises :class:`~finops_api.copilot.errors.AuditUnavailableError` to model
  an unavailable audit store, and which records **every** ``save_*`` call so the
  test can assert nothing was persisted;
* a spy gate (wrapping a real :class:`~finops_api.copilot.command_gate.CommandGate`
  with spy command/override paths) so the test can assert **no** command was
  ever submitted or forwarded.

For each advisory capability (:meth:`CopilotEngine.suggest`,
:meth:`CopilotEngine.propose_reconciliation`, :meth:`CopilotEngine.chat`) and
each fault mode (grounding fault, audit fault) the property asserts:

* **grounding fault** — the engine call raises ``GroundingUnavailableError``;
  no advisory record is saved (``save_*`` never called); no audit is written
  (``append_audit`` is never reached); no command is submitted (the spy gate /
  command path is never called).
* **audit fault** — grounding succeeds but ``append_audit`` raises
  ``AuditUnavailableError``; the engine call raises ``AuditUnavailableError``;
  no advisory record is saved (the audit is written **before** persistence, so
  the blocking failure prevents any ``save_*``); no command is submitted.

**Validates: Requirements 3.6, 11.5**
"""

from __future__ import annotations

import asyncio
from dataclasses import dataclass, field, replace
from types import SimpleNamespace
from typing import Any
from uuid import UUID, uuid4

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.auth import TenantContext
from finops_api.copilot.command_gate import CommandGate
from finops_api.copilot.engine import (
    CopilotEngine,
    ProposeReconciliationRequest,
    SuggestionRequest,
)
from finops_api.copilot.errors import (
    AuditUnavailableError,
    GroundingUnavailableError,
)
from finops_api.copilot.grounding import GroundingContext
from finops_api.copilot.models import (
    AIActionAuditRecord,
    ChatSession,
    ChatTurn,
    ReconciliationProposal,
    Suggestion,
)

# >=100 iterations as required by the property; deadline disabled to keep the
# property robust regardless of per-example construction cost.
_PBT_SETTINGS = settings(max_examples=100, deadline=None)

#: The advisory capabilities driven by the property. Each must fail closed under
#: either fault mode.
_CAPABILITIES = ("suggest", "propose_reconciliation", "chat")

#: The acting context grants only an unrelated read scope; it never matters here
#: because no capability under fault should ever reach the command path at all.
_UNGATED_SCOPE = "ledger:read"


# --------------------------------------------------------------------------- #
# Fault-injecting fakes / spies — network-free collaborators
# --------------------------------------------------------------------------- #
@dataclass
class _FaultStore:
    """A network-free fake store with an injectable audit fault.

    Mirrors the store methods the engine capabilities use and records every
    ``save_*`` call so the test can assert that nothing was persisted when the
    request fails closed. When ``audit_unavailable`` is set, ``append_audit``
    raises :class:`AuditUnavailableError` to model an unavailable audit store.
    """

    audit_unavailable: bool = False
    audit_records: list[AIActionAuditRecord] = field(default_factory=list)
    saved_suggestions: list[Suggestion] = field(default_factory=list)
    saved_proposals: list[ReconciliationProposal] = field(default_factory=list)
    saved_turns: list[tuple[UUID, ChatTurn]] = field(default_factory=list)

    @property
    def saved_count(self) -> int:
        """Total number of advisory records persisted across all kinds."""
        return (
            len(self.saved_suggestions)
            + len(self.saved_proposals)
            + len(self.saved_turns)
        )

    async def append_audit(
        self, ctx: TenantContext, record: AIActionAuditRecord
    ) -> AIActionAuditRecord:
        if self.audit_unavailable:
            # Model an unavailable audit store: the action must be blocked.
            raise AuditUnavailableError(ctx.tenant_id)
        persisted = AIActionAuditRecord(
            id=record.id or uuid4(),
            tenant_id=UUID(str(ctx.tenant_id)),
            user_id=UUID(str(ctx.user_id)),
            capability=record.capability,
            action_kind=record.action_kind,
            operation_ref=record.operation_ref,
            lm_invocation_ref=record.lm_invocation_ref,
        )
        self.audit_records.append(persisted)
        return persisted

    async def save_suggestion(
        self, ctx: TenantContext, suggestion: Suggestion
    ) -> Suggestion:
        saved = replace(
            suggestion,
            id=suggestion.id or uuid4(),
            created_by_user_id=UUID(str(ctx.user_id)),
        )
        self.saved_suggestions.append(saved)
        return saved

    async def save_proposal(
        self, ctx: TenantContext, proposal: ReconciliationProposal
    ) -> ReconciliationProposal:
        saved = replace(
            proposal,
            id=proposal.id or uuid4(),
            created_by_user_id=UUID(str(ctx.user_id)),
        )
        self.saved_proposals.append(saved)
        return saved

    async def read_session(self, ctx: TenantContext, session_id: UUID) -> ChatSession:
        # Chat is always driven with session_id=None here, so this is never
        # reached; raise to mirror the real store's miss behavior.
        raise KeyError(session_id)

    async def save_chat_turn(
        self, ctx: TenantContext, session_id: UUID, turn: ChatTurn
    ) -> ChatTurn:
        saved = replace(turn, id=turn.id or uuid4())
        self.saved_turns.append((session_id, saved))
        return saved


class _CommitSpy:
    """Spy for ``ledger_client.commit_transaction``; records every call."""

    def __init__(self) -> None:
        self.calls: list[dict] = []

    def __call__(self, **kwargs: object) -> object:
        self.calls.append(kwargs)
        return object()


class _OverrideSpy:
    """Spy for the override forwarder; records every call."""

    def __init__(self) -> None:
        self.calls: list[dict] = []

    def __call__(self, *, ctx: TenantContext, payload: dict) -> object:
        self.calls.append({"ctx": ctx, "payload": payload})
        return object()


class _SpyGate:
    """Wraps a real :class:`CommandGate`, recording every ``submit`` call.

    Delegates to a genuine gate so real scope enforcement is exercised if it is
    ever reached; the recorded calls let the test assert that a failing-closed
    request never asks the gate to submit anything.
    """

    def __init__(self, real_gate: CommandGate) -> None:
        self._real = real_gate
        self.submit_calls: list[dict] = []

    async def submit(self, ctx: TenantContext, action: Any, **kwargs: Any) -> Any:
        self.submit_calls.append({"ctx": ctx, "action": action, "kwargs": kwargs})
        return await self._real.submit(ctx, action, **kwargs)


# --- Deterministic, network-free fake DSPy modules ---------------------------
# The engine constructs a module via its factory and invokes it like a callable;
# these fakes produce every output field the capability reads without touching
# DSPy or any external endpoint. They are only ever invoked in the audit-fault
# case (grounding-fault short-circuits before module invocation).


class _FakeSuggestionModule:
    """Returns a fixed advisory prediction for the suggestion capability."""

    def __call__(self, **_: Any) -> SimpleNamespace:
        return SimpleNamespace(
            suggested_account="6000-Meals", rationale="scripted rationale"
        )


class _FakeReconciliationModule:
    """Returns a fixed advisory prediction for the reconciliation capability."""

    def __call__(self, **_: Any) -> SimpleNamespace:
        return SimpleNamespace(
            matched_candidate=None, match_confidence="0.5", rationale="scripted"
        )


class _FakeChatModule:
    """Returns a fixed, non-actionable prediction for the chat capability."""

    def __call__(self, **_: Any) -> SimpleNamespace:
        return SimpleNamespace(answer="scripted answer", proposed_action="NONE")


async def _ok_grounding(
    registry: object, catalog: object, ctx: TenantContext, *, options: object = None
) -> GroundingContext:
    """Return a fixed, network-free grounding for the acting tenant only."""
    return GroundingContext(tenant_id=str(ctx.tenant_id))


async def _failing_grounding(
    registry: object, catalog: object, ctx: TenantContext, *, options: object = None
) -> GroundingContext:
    """Model a resolver failure: yield no grounding, fail closed (Req 3.6)."""
    raise GroundingUnavailableError(ctx.tenant_id)


def _make_ctx() -> TenantContext:
    """An acting context lacking both gated scopes (only an unrelated read)."""
    tenant = str(uuid4())
    return TenantContext(
        user_id=str(uuid4()),
        tenant_id=tenant,
        schema_name=f"tenant_{tenant.replace('-', '')[:16]}",
        scopes=[_UNGATED_SCOPE],
    )


def _build_engine(
    store: _FaultStore, gate: _SpyGate, *, grounding_fn: Any
) -> CopilotEngine:
    """Construct an engine wired to the fault injectors and fake modules."""
    return CopilotEngine(
        registry=None,  # type: ignore[arg-type]
        catalog=None,  # type: ignore[arg-type]
        store=store,  # type: ignore[arg-type]
        gate=gate,  # type: ignore[arg-type]
        grounding_fn=grounding_fn,
        module_factory=_FakeSuggestionModule,  # type: ignore[arg-type]
        reconciliation_module_factory=_FakeReconciliationModule,  # type: ignore[arg-type]
        chat_module_factory=_FakeChatModule,  # type: ignore[arg-type]
    )


def _invoke_capability(
    engine: CopilotEngine, ctx: TenantContext, capability: str, text: str
) -> Any:
    """Drive one advisory capability with the given untrusted text."""
    if capability == "suggest":
        return asyncio.run(
            engine.suggest(ctx, SuggestionRequest(transaction_text=text))
        )
    if capability == "propose_reconciliation":
        return asyncio.run(
            engine.propose_reconciliation(
                ctx,
                ProposeReconciliationRequest(
                    bank_transaction_id=uuid4(),
                    bank_transaction=text,
                    candidates=[(uuid4(), "candidate description")],
                ),
            )
        )
    # chat — always a fresh session so no read_session is needed.
    return asyncio.run(engine.chat(ctx, None, text))


# Free-text inputs (including empty) that drive each capability's untrusted field.
_text = st.text(
    alphabet=st.characters(min_codepoint=32, max_codepoint=126),
    min_size=0,
    max_size=80,
)


# --------------------------------------------------------------------------- #
# Property 14 — grounding fault: fail closed before any output or command
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(capability=st.sampled_from(_CAPABILITIES), text=_text)
def test_fails_closed_when_grounding_unavailable(capability: str, text: str) -> None:
    """A resolver failure makes every capability fail closed immediately (Req 3.6)."""
    store = _FaultStore(audit_unavailable=False)
    commit_spy = _CommitSpy()
    override_spy = _OverrideSpy()
    gate = _SpyGate(
        CommandGate(store, commit_fn=commit_spy, override_fn=override_spy)  # type: ignore[arg-type]
    )
    engine = _build_engine(store, gate, grounding_fn=_failing_grounding)
    ctx = _make_ctx()

    # The request fails immediately with the grounding error.
    with pytest.raises(GroundingUnavailableError):
        _invoke_capability(engine, ctx, capability, text)

    # No advisory output was produced/persisted (Req 3.6).
    assert store.saved_count == 0
    # No audit was written — grounding short-circuits before any audit attempt.
    assert store.audit_records == []
    # No command was submitted or forwarded.
    assert gate.submit_calls == []
    assert commit_spy.calls == []
    assert override_spy.calls == []


# --------------------------------------------------------------------------- #
# Property 14 — audit fault: fail closed before any output or command
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(capability=st.sampled_from(_CAPABILITIES), text=_text)
def test_fails_closed_when_audit_unavailable(capability: str, text: str) -> None:
    """An unavailable audit store makes every capability fail closed (Req 11.5)."""
    store = _FaultStore(audit_unavailable=True)
    commit_spy = _CommitSpy()
    override_spy = _OverrideSpy()
    gate = _SpyGate(
        CommandGate(store, commit_fn=commit_spy, override_fn=override_spy)  # type: ignore[arg-type]
    )
    # Grounding succeeds; the failure is solely the unavailable audit store.
    engine = _build_engine(store, gate, grounding_fn=_ok_grounding)
    ctx = _make_ctx()

    # The request fails immediately with the audit error.
    with pytest.raises(AuditUnavailableError):
        _invoke_capability(engine, ctx, capability, text)

    # No advisory record was persisted: the PRODUCED audit is written BEFORE any
    # save_*, so its blocking failure prevents persistence entirely (Req 11.5).
    assert store.saved_count == 0
    # The audit append was attempted and raised, so nothing was recorded.
    assert store.audit_records == []
    # No command was submitted or forwarded.
    assert gate.submit_calls == []
    assert commit_spy.calls == []
    assert override_spy.calls == []
