"""Exception hierarchy for the AI Copilot (DSPy) subsystem.

This module defines the small, explicit exception hierarchy raised by the
``finops_api.copilot`` package. Each exception models one distinct failure mode
of the advisory, command-routed copilot so callers and property tests can assert
on the precise cause:

* :class:`CopilotConfigError` — a required ``LM_Backend`` configuration
  environment variable is absent or empty when the engine initializes; the
  copilot fails fast, names the offending variable, and issues no
  ``LM_Backend`` request (Requirements 1.5, 12.1).
* :class:`GroundingUnavailableError` — the ``Connection_Resolver`` failed to
  return a connection for the acting ``TenantContext``, so no
  ``Grounding_Context`` can be assembled; the request fails closed, producing
  no advisory output and submitting no command (Requirement 3.6).
* :class:`AuditUnavailableError` — the ``AI_Action_Audit_Record`` store is
  unavailable when an AI action would be recorded; the action is blocked,
  producing no advisory output and submitting no command until the audit store
  is available (Requirement 11.5).
* :class:`AuthorizationDeniedError` — a ``Scope_Gated_Action`` requires an
  ``Operation_Scope`` absent from the acting ``TenantContext``; the action is
  denied before submission with no command and no ledger change (Requirements
  9.3, 5.4, 6.4, 8.4).

Like the persistence layer's :mod:`finops_api.db.errors`, each exception carries
the offending identifier both as a structured attribute and inside its
human-readable message, so failures are self-describing in logs and tests.
"""

from __future__ import annotations

__all__ = [
    "CopilotError",
    "CopilotConfigError",
    "GroundingUnavailableError",
    "AuditUnavailableError",
    "AuthorizationDeniedError",
]


class CopilotError(Exception):
    """Base class for all AI Copilot subsystem failures.

    Catching this type captures every configuration, grounding, audit, and
    authorization failure raised by the copilot without catching unrelated
    exceptions.
    """


class CopilotConfigError(CopilotError):
    """A required ``LM_Backend`` configuration variable is missing or empty.

    Raised when the ``Copilot_Engine`` initializes its ``LM_Backend`` and a
    required configuration environment variable (for example
    ``COPILOT_LM_PROVIDER`` or one of the ``AZURE_OPENAI_*`` variables) is
    absent or empty. The copilot fails fast, names the offending variable, and
    issues no ``LM_Backend`` request (Requirements 1.5, 12.1).

    Attributes:
        variable_name: The name of the offending environment variable.
    """

    def __init__(self, variable_name: str) -> None:
        self.variable_name = variable_name
        super().__init__(f"{variable_name} is missing or empty")


class GroundingUnavailableError(CopilotError):
    """The acting tenant's grounding could not be assembled.

    Raised when the ``Connection_Resolver`` fails to return a valid connection
    for the acting ``TenantContext`` (for example it raises a
    ``TenantResolutionError`` or ``SiloRoutingError``), so no
    ``Grounding_Context`` can be built. The copilot request fails immediately,
    produces no advisory output, and submits no ``Authorized_Command_Path``
    operation (Requirement 3.6).

    Attributes:
        tenant_id: The acting tenant identifier whose grounding is unavailable.
    """

    def __init__(self, tenant_id: object) -> None:
        self.tenant_id = tenant_id
        super().__init__(
            "Grounding is unavailable: the Connection_Resolver returned no "
            f"connection for tenant_id={tenant_id!r}"
        )


class AuditUnavailableError(CopilotError):
    """The append-only AI action audit store is unavailable.

    Raised when an ``AI_Action_Audit_Record`` would be written for a copilot
    action but the audit store cannot be reached. The copilot blocks the
    action, produces no advisory output, and submits no
    ``Authorized_Command_Path`` operation until the audit store is available
    (Requirement 11.5).

    Attributes:
        tenant_id: The acting tenant identifier whose audit write failed.
    """

    def __init__(self, tenant_id: object) -> None:
        self.tenant_id = tenant_id
        super().__init__(
            "AI action audit store is unavailable; blocking the action for "
            f"tenant_id={tenant_id!r}"
        )


class AuthorizationDeniedError(CopilotError):
    """A scope-gated action lacked a required ``Operation_Scope``.

    Raised when a ``Scope_Gated_Action`` requires an ``Operation_Scope`` that is
    absent from the acting ``TenantContext.scopes``. The action is denied before
    submission: no ``Authorized_Command_Path`` operation is submitted and no
    ledger state change occurs (Requirements 9.3, 5.4, 6.4, 8.4).

    Attributes:
        required_scope: The ``Operation_Scope`` the denied action required.
        action: The name of the denied scope-gated action, when known.
    """

    def __init__(self, required_scope: str, action: str | None = None) -> None:
        self.required_scope = required_scope
        self.action = action
        if action is None:
            message = f"Authorization denied: missing required scope {required_scope!r}"
        else:
            message = (
                f"Authorization denied for action {action!r}: missing required "
                f"scope {required_scope!r}"
            )
        super().__init__(message)
