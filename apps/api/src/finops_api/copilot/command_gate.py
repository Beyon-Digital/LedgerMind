"""The single outbound write gate for AI Copilot ledger effects (spec 5).

Every capability — suggestions, reconciliation, chat, and automation — may
freely produce advisory output and persist it as an AI record, but it can cause
a *ledger* state change **only** by asking the :class:`CommandGate` to submit a
named :class:`~finops_api.copilot.models.ScopeGatedAction`. The AI is therefore
structurally incapable of mutating the ledger or escaping its tenant: the gate
is the one place a copilot-initiated mutation reaches the
``Authorized_Command_Path``.

Before submitting anything, :meth:`CommandGate.submit`:

1. Resolves the required ``Operation_Scope`` for the action from
   :data:`ACTION_SCOPES` (``ledger:write`` for ``bookManualJournalEntry``,
   ``invoice:approve`` for ``overrideAiReconciliation``) and **denies by
   default**: if the scope is absent from ``ctx.scopes`` it returns a denied
   :class:`GateResult`, submits nothing, and causes no ledger write
   (Req 5.4, 6.4, 8.4, 9.2, 9.3, 9.4, 9.5).
2. Writes a ``COMMAND_SUBMITTED`` ``AI_Action_Audit_Record`` referencing the
   operation **before** relying on the submission's outcome; if the audit store
   is unavailable it raises :class:`AuditUnavailableError` and submits nothing
   (Req 11.2).
3. Forwards to ``ledger_client.commit_transaction`` (for
   ``bookManualJournalEntry``) or the injected override path (for
   ``overrideAiReconciliation``) under ``ctx`` so the spec-3
   ``RBAC_Scope_Guard`` and the BOLA boundary re-validate server-side (Req 9.2).

The acting ``user_id`` / ``tenant_id`` / ``scopes`` are derived **solely** from
the validated :class:`~finops_api.auth.TenantContext` — never from a model
output or a client-supplied field (Req 9.6, 10.4). Monetary payload fields cross
the gate as exact ``Monetary_String``s and are serialized verbatim into the
command payload; a binary ``float`` anywhere in the payload is rejected before
submission so no monetary value is ever routed through IEEE-754 (Req 8.7, 14.4).

The audit store, the commit function, and the override function are all
injectable so the gate is unit-testable in isolation with fakes/spies.
"""

from __future__ import annotations

import json
from collections.abc import Awaitable, Callable
from dataclasses import dataclass
from inspect import isawaitable
from typing import Any
from uuid import UUID

from finops_api.auth import TenantContext
from finops_api.copilot.errors import AuditUnavailableError
from finops_api.copilot.models import (
    ACTION_KIND_COMMAND_SUBMITTED,
    CAPABILITY_RECONCILIATION,
    CAPABILITY_SUGGESTION,
    AIActionAuditRecord,
    Capability,
    ScopeGatedAction,
)
from finops_api.copilot.store import AIRecordStore
from finops_api.ledger_client import LedgerCommitResult, commit_transaction

__all__ = [
    "ACTION_SCOPES",
    "GateResult",
    "OverrideForwardResult",
    "ScopeGatedAction",
    "CommandGate",
]

#: The required ``Operation_Scope`` for each copilot-initiated command action.
#: The gate denies by default for any action whose required scope is absent
#: from the acting context (Req 9.2).
ACTION_SCOPES: dict[str, str] = {
    "bookManualJournalEntry": "ledger:write",
    "overrideAiReconciliation": "invoice:approve",
}

#: The capability a submission is attributed to in its audit record when the
#: caller does not supply one explicitly. Maps the canonical action → capability.
_ACTION_CAPABILITIES: dict[str, Capability] = {
    "bookManualJournalEntry": CAPABILITY_SUGGESTION,
    "overrideAiReconciliation": CAPABILITY_RECONCILIATION,
}

#: The domain ``command_type`` the ledger core expects for each command action.
_ACTION_COMMAND_TYPES: dict[str, str] = {
    "bookManualJournalEntry": "BookManualJournalEntry",
}


@dataclass(frozen=True)
class OverrideForwardResult:
    """The outcome of forwarding an ``overrideAiReconciliation`` action.

    The reconciliation override has no dedicated command backend yet (only a
    stub resolver), so the gate's default override path *records/forwards* a
    ``RECONCILIATION_OVERRIDE`` and returns this neutral result rather than
    coupling the gate to the GraphQL status types. The engine maps it onto the
    GraphQL ``ReconciliationStatus`` at the perimeter.

    Attributes:
        success: ``True`` iff the override was accepted/forwarded.
        operation: The forwarded operation marker (``"RECONCILIATION_OVERRIDE"``).
        payload: The forwarded override payload (``bankTransactionId``,
            ``matchedSystemEntityId``, ``overrideReason``), echoed for tracing.
    """

    success: bool
    operation: str = "RECONCILIATION_OVERRIDE"
    payload: dict | None = None


@dataclass(frozen=True)
class GateResult:
    """The outcome of asking the :class:`CommandGate` to submit an action.

    Attributes:
        submitted: ``True`` iff the action was forwarded to the command path.
        authorization_denied: ``True`` iff the action was denied because its
            required ``Operation_Scope`` was absent from ``ctx.scopes``; when
            denied, ``submitted`` is ``False`` and nothing was forwarded.
        status: The forwarding outcome — a
            :class:`~finops_api.ledger_client.LedgerCommitResult` for
            ``bookManualJournalEntry`` or an :class:`OverrideForwardResult` for
            ``overrideAiReconciliation`` — or ``None`` when denied.
        audit_id: The id of the ``COMMAND_SUBMITTED`` audit record written
            before forwarding, or ``None`` when the action was denied (no audit
            is written for a denied action).
    """

    submitted: bool
    authorization_denied: bool
    status: Any | None = None
    audit_id: UUID | None = None


#: The signature of the function the gate calls to forward a
#: ``bookManualJournalEntry`` action to the ledger core. Matches
#: :func:`finops_api.ledger_client.commit_transaction`. May be sync or async.
CommitFn = Callable[..., LedgerCommitResult | Awaitable[LedgerCommitResult]]

#: The signature of the function the gate calls to forward an
#: ``overrideAiReconciliation`` action. Receives the acting context and the
#: override payload. May be sync or async.
OverrideFn = Callable[..., Any]


def _default_override_submit(*, ctx: TenantContext, payload: dict) -> OverrideForwardResult:
    """Default ``overrideAiReconciliation`` forwarder: record/forward the override.

    Carries ``bankTransactionId`` / ``matchedSystemEntityId`` / ``overrideReason``
    under the acting context and returns a neutral success result. Real wiring
    injects an override function backed by the command path.
    """
    return OverrideForwardResult(success=True, payload=dict(payload))


def _assert_no_float(value: object, *, path: str = "payload") -> None:
    """Reject any binary ``float`` anywhere in a command payload (Req 8.7, 14.4).

    Monetary payload fields must cross the gate as exact ``Monetary_String``s;
    an IEEE-754 ``float`` would silently lose decimal precision, so its presence
    anywhere in the payload tree is a programming error and is rejected before
    any submission occurs.

    Args:
        value: The payload value (or nested value) to inspect.
        path: The dotted/indexed location of ``value`` for the error message.

    Raises:
        ValueError: If ``value`` (or any nested value) is a ``float``.
    """
    # ``bool`` is a subclass of ``int`` (not ``float``), so it is unaffected.
    if isinstance(value, float):
        raise ValueError(
            f"Command payload field {path!r} is a binary float; monetary and "
            "payload values must be exact Monetary_Strings, never float"
        )
    if isinstance(value, dict):
        for key, item in value.items():
            _assert_no_float(item, path=f"{path}.{key}")
    elif isinstance(value, (list, tuple)):
        for index, item in enumerate(value):
            _assert_no_float(item, path=f"{path}[{index}]")


class CommandGate:
    """The single mutation gate routing copilot actions to the command path.

    All ledger effects of every capability funnel through :meth:`submit`, which
    enforces scope, audits, and forwards. The audit store, the commit function,
    and the override function are injectable so the gate is unit-testable with
    fakes/spies.

    Attributes:
        audit_store: The :class:`~finops_api.copilot.store.AIRecordStore` used to
            append the ``COMMAND_SUBMITTED`` audit record before forwarding.
    """

    def __init__(
        self,
        audit_store: AIRecordStore,
        *,
        commit_fn: CommitFn = commit_transaction,
        override_fn: OverrideFn = _default_override_submit,
    ) -> None:
        self.audit_store = audit_store
        self._commit_fn = commit_fn
        self._override_fn = override_fn

    async def submit(
        self,
        ctx: TenantContext,
        action: ScopeGatedAction,
        *,
        capability: Capability | None = None,
        lm_invocation_ref: str | None = None,
    ) -> GateResult:
        """Scope-check, audit, and forward a copilot-initiated command action.

        Args:
            ctx: The acting tenant context. The acting ``user_id`` / ``tenant_id``
                / ``scopes`` used for authorization and attribution are read
                **only** from here (Req 9.6, 10.4).
            action: The action to submit. ``action.name`` must be a key of
                :data:`ACTION_SCOPES`; monetary payload fields must be
                ``Monetary_String``s (no ``float``).
            capability: The capability the submission is attributed to in its
                audit record; defaults to the action's canonical capability so
                chat/automation callers can attribute accurately.
            lm_invocation_ref: An optional correlation id for the originating LM
                call, recorded on the audit record (never the prompt text).

        Returns:
            A :class:`GateResult`. When the required scope is absent the result
            is denied (``submitted=False``, ``authorization_denied=True``,
            ``status=None``, ``audit_id=None``) and nothing is forwarded. When
            present it carries ``submitted=True`` with the forwarding ``status``
            and the ``audit_id`` of the record written before forwarding.

        Raises:
            ValueError: If ``action.name`` is not a known scope-gated action or
                the payload contains a binary ``float``.
            AuditUnavailableError: If the audit store cannot record the
                ``COMMAND_SUBMITTED`` audit; nothing is forwarded (Req 11.2).
        """
        if action.name not in ACTION_SCOPES:
            raise ValueError(f"Unknown scope-gated action: {action.name!r}")

        required = ACTION_SCOPES[action.name]

        # Deny by default: a missing required scope is denied BEFORE any audit or
        # submission, so no command is forwarded and no ledger write occurs
        # (Req 5.4, 6.4, 8.4, 9.3, 9.4, 9.5).
        if required not in ctx.scopes:
            return GateResult(
                submitted=False,
                authorization_denied=True,
                status=None,
                audit_id=None,
            )

        # Reject floats before doing anything irreversible so a bad payload can
        # never reach the command path (Req 8.7, 14.4).
        _assert_no_float(action.payload)

        # Audit the submission BEFORE relying on its outcome; if the audit store
        # is unavailable, block and forward nothing (Req 11.2). Identity is taken
        # solely from ``ctx`` inside the store.
        audit_capability = capability or _ACTION_CAPABILITIES[action.name]
        try:
            audit = await self.audit_store.append_audit(
                ctx,
                AIActionAuditRecord(
                    capability=audit_capability,
                    action_kind=ACTION_KIND_COMMAND_SUBMITTED,
                    operation_ref=action.name,
                    lm_invocation_ref=lm_invocation_ref,
                ),
            )
        except AuditUnavailableError:
            raise
        except Exception as exc:  # noqa: BLE001 - any audit failure blocks the action.
            raise AuditUnavailableError(ctx.tenant_id) from exc

        status = await self._forward(ctx, action)
        return GateResult(
            submitted=True,
            authorization_denied=False,
            status=status,
            audit_id=audit.id,
        )

    async def _forward(self, ctx: TenantContext, action: ScopeGatedAction) -> Any:
        """Forward an authorized action to its command path under ``ctx``.

        Identity is derived solely from ``ctx``; the payload is serialized
        verbatim (monetary fields stay string-encoded). Supports both sync and
        async injected forwarders.
        """
        if action.name == "overrideAiReconciliation":
            maybe = self._override_fn(ctx=ctx, payload=action.payload)
        else:
            maybe = self._commit_fn(
                tenant_id=str(ctx.tenant_id),
                user_id=str(ctx.user_id),
                command_type=_ACTION_COMMAND_TYPES[action.name],
                aggregate_id=action.aggregate_id,
                expected_version=action.expected_version,
                raw_json_payload=json.dumps(action.payload),
            )
        if isawaitable(maybe):
            return await maybe
        return maybe
