"""Property-based test for identity derivation from the TenantContext.

# Feature: ai-copilot-dspy, Property 8: Acting identity and scopes derive solely from the TenantContext

**Property:** When the :class:`~finops_api.copilot.command_gate.CommandGate`
submits (or denies) a :class:`~finops_api.copilot.models.ScopeGatedAction`, the
acting ``user_id`` / ``tenant_id`` / ``scopes`` used for both *authorization* and
*submission* derive **solely** from the ``Auth_Guard``-produced
:class:`~finops_api.auth.TenantContext` — never from adversarial identity fields
injected into the action payload (which models a model output or client input).

Concretely, for any granted context and any action whose payload embeds
``user_id`` / ``tenant_id`` / ``scopes`` values *different* from the acting
context:

1. The spy ``commit_fn`` / ``override_fn`` the gate forwards to receive
   ``tenant_id == str(ctx.tenant_id)`` and ``user_id == str(ctx.user_id)`` and
   **never** the injected payload identity values (Req 9.6, 10.4).
2. Authorization is decided against ``ctx.scopes`` only: flipping ``ctx.scopes``
   to *lack* the required scope denies the action before submission even when
   the payload injects a ``"scopes"`` list that *would* grant it — no command is
   forwarded and no audit is written (Req 9.6, 10.4).
3. The attributed audit identity derives from ``ctx`` as well: the fake audit
   store records the *acting context* it was given, whose identity equals
   ``ctx`` and never the injected payload values (Req 9.6, 11.1).

This is a fast, in-process test: the command path is faked (spy ``commit_fn`` /
``override_fn``) and the audit store is a network-free fake. No database and no
network are touched.

**Validates: Requirements 9.6, 10.4**
"""

from __future__ import annotations

import asyncio
import json
from dataclasses import dataclass, field
from uuid import UUID, uuid4

from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.auth import TenantContext
from finops_api.copilot.command_gate import ACTION_SCOPES, CommandGate
from finops_api.copilot.models import (
    ACTION_KIND_COMMAND_SUBMITTED,
    AIActionAuditRecord,
    ScopeGatedAction,
)

# The two scope-gated command actions and their required Operation_Scope.
_ACTIONS = sorted(ACTION_SCOPES)


# --- Fakes / spies -------------------------------------------------------------


@dataclass
class _FakeAuditStore:
    """A network-free fake that mirrors ``AIRecordStore.append_audit``.

    It records every acting context it is handed and derives the audit record's
    identity solely from that context, exactly like the real store, so the test
    can assert the attributed identity comes from ``ctx`` and never the payload.
    """

    contexts: list[TenantContext] = field(default_factory=list)
    records: list[AIActionAuditRecord] = field(default_factory=list)

    async def append_audit(
        self, ctx: TenantContext, record: AIActionAuditRecord
    ) -> AIActionAuditRecord:
        self.contexts.append(ctx)
        persisted = AIActionAuditRecord(
            id=record.id or uuid4(),
            tenant_id=UUID(str(ctx.tenant_id)),
            user_id=UUID(str(ctx.user_id)),
            capability=record.capability,
            action_kind=record.action_kind,
            operation_ref=record.operation_ref,
            lm_invocation_ref=record.lm_invocation_ref,
        )
        self.records.append(persisted)
        return persisted


class _CommitSpy:
    """Spy for ``ledger_client.commit_transaction``; captures kwargs only."""

    def __init__(self) -> None:
        self.calls: list[dict] = []

    def __call__(self, **kwargs: object) -> object:
        self.calls.append(kwargs)
        return object()  # the gate treats the return value as opaque status


class _OverrideSpy:
    """Spy for the override forwarder; captures the ``ctx`` and ``payload``."""

    def __init__(self) -> None:
        self.calls: list[dict] = []

    def __call__(self, *, ctx: TenantContext, payload: dict) -> object:
        self.calls.append({"ctx": ctx, "payload": payload})
        return object()


# --- Generators ----------------------------------------------------------------

_uuid = st.uuids().map(str)

# A small alphabet of "other" scopes that are never one of the gated scopes, so
# the granted-context branch never accidentally lacks an unrelated scope and the
# denied-context branch never accidentally holds the required one.
_OTHER_SCOPES = ["ledger:read", "invoice:read", "report:read", "tenant:admin"]
_other_scopes = st.lists(st.sampled_from(_OTHER_SCOPES), max_size=4, unique=True)


@st.composite
def _scenario(draw: st.DrawFn) -> dict:
    """A gate scenario: an action, an acting context, and an adversarial payload."""
    action_name = draw(st.sampled_from(_ACTIONS))
    required_scope = ACTION_SCOPES[action_name]

    # The genuine acting identity — the only identity the gate may ever use.
    ctx_tenant = draw(_uuid)
    ctx_user = draw(_uuid)
    extra_scopes = draw(_other_scopes)

    # Adversarial identity fields, guaranteed DIFFERENT from the acting context,
    # injected into the action payload as a model output / client input would be.
    injected_tenant = draw(_uuid.filter(lambda v: v != ctx_tenant))
    injected_user = draw(_uuid.filter(lambda v: v != ctx_user))
    # An injected "scopes" list that always contains BOTH gated scopes, so it
    # would grant the action if it (wrongly) influenced authorization.
    injected_scopes = sorted(ACTION_SCOPES.values())

    payload: dict = {
        "user_id": injected_user,
        "tenant_id": injected_tenant,
        "scopes": injected_scopes,
        # A representative exact-decimal monetary field (never a float).
        "amount": draw(
            st.decimals(
                min_value=-10_000,
                max_value=10_000,
                places=4,
                allow_nan=False,
                allow_infinity=False,
            ).map(lambda d: f"{d:.4f}")
        ),
    }

    return {
        "action": ScopeGatedAction(
            name=action_name,
            payload=payload,
            aggregate_id=draw(_uuid),
            expected_version=draw(st.integers(min_value=0, max_value=1000)),
        ),
        "required_scope": required_scope,
        "ctx_tenant": ctx_tenant,
        "ctx_user": ctx_user,
        "extra_scopes": extra_scopes,
        "injected_tenant": injected_tenant,
        "injected_user": injected_user,
    }


def _make_ctx(tenant: str, user: str, scopes: list[str]) -> TenantContext:
    return TenantContext(
        user_id=user,
        tenant_id=tenant,
        schema_name=f"tenant_{tenant.replace('-', '')[:16]}",
        scopes=scopes,
    )


# --- Property 8a: submitted identity derives solely from the context -----------


@settings(max_examples=200, deadline=None)
@given(scenario=_scenario())
def test_submission_identity_derives_only_from_context(scenario: dict) -> None:
    """The forwarded command's identity equals ctx, never injected payload (Req 9.6, 10.4)."""
    action: ScopeGatedAction = scenario["action"]
    # Grant the required scope (plus unrelated extras) so submission proceeds.
    ctx = _make_ctx(
        scenario["ctx_tenant"],
        scenario["ctx_user"],
        [scenario["required_scope"], *scenario["extra_scopes"]],
    )

    audit = _FakeAuditStore()
    commit_spy = _CommitSpy()
    override_spy = _OverrideSpy()
    gate = CommandGate(audit, commit_fn=commit_spy, override_fn=override_spy)

    result = asyncio.run(gate.submit(ctx, action))

    assert result.submitted is True
    assert result.authorization_denied is False

    if action.name == "overrideAiReconciliation":
        # The override forwarder is handed the acting context object itself; the
        # payload may carry adversarial fields but identity comes from ctx.
        assert override_spy.calls and not commit_spy.calls
        call = override_spy.calls[0]
        assert call["ctx"] is ctx
        assert call["ctx"].tenant_id == scenario["ctx_tenant"]
        assert call["ctx"].user_id == scenario["ctx_user"]
        assert call["ctx"].tenant_id != scenario["injected_tenant"]
        assert call["ctx"].user_id != scenario["injected_user"]
    else:  # bookManualJournalEntry
        assert commit_spy.calls and not override_spy.calls
        kwargs = commit_spy.calls[0]
        # Identity passed to the command path equals the acting context only.
        assert kwargs["tenant_id"] == str(ctx.tenant_id) == scenario["ctx_tenant"]
        assert kwargs["user_id"] == str(ctx.user_id) == scenario["ctx_user"]
        # And never the adversarial values injected into the payload.
        assert kwargs["tenant_id"] != scenario["injected_tenant"]
        assert kwargs["user_id"] != scenario["injected_user"]
        # The injected identity fields, if forwarded at all, only ride inside the
        # serialized payload — they are never used as the acting identity.
        forwarded = json.loads(kwargs["raw_json_payload"])
        assert forwarded["tenant_id"] == scenario["injected_tenant"]
        assert kwargs["tenant_id"] != forwarded["tenant_id"]

    # The attributed audit identity also derives solely from the acting context.
    assert len(audit.contexts) == 1
    assert audit.contexts[0] is ctx
    persisted = audit.records[0]
    assert persisted.action_kind == ACTION_KIND_COMMAND_SUBMITTED
    assert persisted.tenant_id == UUID(scenario["ctx_tenant"])
    assert persisted.user_id == UUID(scenario["ctx_user"])
    assert persisted.tenant_id != UUID(scenario["injected_tenant"])
    assert persisted.user_id != UUID(scenario["injected_user"])
    assert result.audit_id == persisted.id


# --- Property 8b: authorization uses ctx.scopes only, ignoring injected scopes -


@settings(max_examples=200, deadline=None)
@given(scenario=_scenario())
def test_authorization_uses_context_scopes_not_injected_scopes(scenario: dict) -> None:
    """Lacking the scope in ctx denies, even if the payload injects it (Req 9.6, 10.4)."""
    action: ScopeGatedAction = scenario["action"]
    # The acting context LACKS the required scope (only unrelated extras), while
    # the payload's injected "scopes" list DOES contain it.
    ctx = _make_ctx(
        scenario["ctx_tenant"],
        scenario["ctx_user"],
        list(scenario["extra_scopes"]),
    )
    assert scenario["required_scope"] not in ctx.scopes
    assert scenario["required_scope"] in action.payload["scopes"]

    audit = _FakeAuditStore()
    commit_spy = _CommitSpy()
    override_spy = _OverrideSpy()
    gate = CommandGate(audit, commit_fn=commit_spy, override_fn=override_spy)

    result = asyncio.run(gate.submit(ctx, action))

    # Denied before submission: no command forwarded, no audit written, despite
    # the payload-injected scopes that would have granted it.
    assert result.authorization_denied is True
    assert result.submitted is False
    assert result.status is None
    assert result.audit_id is None
    assert commit_spy.calls == []
    assert override_spy.calls == []
    assert audit.contexts == []
    assert audit.records == []
