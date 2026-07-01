"""RBAC scope enforcement for the GraphQL perimeter (deny-by-default).

This module layers a Role-Based Access Control (RBAC) scope guard on top of the
existing BOLA tenant boundary enforced by
:class:`~finops_api.graphql_schema.TenantContextRequired`. It is implemented as a
Strawberry *field permission* (:class:`strawberry.BasePermission`), so it
composes with the existing perimeter guard on a single field's
``permission_classes`` and runs *before* the resolver body executes.

The two cross-cutting invariants this module upholds:

1. **Deny-by-default.** An operation is permitted only when *every* required
   :data:`Operation_Scope` it declares is present in the resolved
   :class:`~finops_api.auth.TenantContext`'s ``scopes``. Any missing scope
   yields an :data:`Authorization_Error` (a :class:`graphql.GraphQLError` with
   ``code = "FORBIDDEN"``) and the resolver body never runs, so no domain data
   is returned (Requirements 1.2, 1.3, 1.4, 1.5).

2. **Concurrency-safety.** The required scopes are stored as an immutable
   per-instance tuple at construction time, and the guard raises inside
   ``has_permission`` rather than mutating any request-scoped state. The shared
   permission instance therefore carries no mutable per-request data, mirroring
   the note on :class:`TenantContextRequired`.

The :data:`REQUIRED_SCOPES` table declares, once, the required scope set for
each PRD §3.1 operation (Requirement 1.1); each guarded field applies the
matching entry alongside ``TenantContextRequired``.
"""

from __future__ import annotations

from typing import Any

import strawberry
from graphql import GraphQLError

from ..auth import TenantContext

__all__ = [
    "ScopeRequired",
    "REQUIRED_SCOPES",
]


#: Per-operation required-scope table (Requirement 1.1). Each PRD §3.1 operation
#: maps to the immutable tuple of ``Operation_Scope``s a caller must hold. Applied
#: on each field's ``permission_classes`` alongside ``TenantContextRequired``.
REQUIRED_SCOPES: dict[str, tuple[str, ...]] = {
    "getAccountBalances": ("ledger:read",),
    "getTransactionLedger": ("ledger:read",),
    "getPrivateDocumentUrl": ("ledger:read",),
    "bookManualJournalEntry": ("ledger:write",),
    "overrideAiReconciliation": ("invoice:approve",),
}


def _tenant_context_from_info(info: strawberry.Info) -> TenantContext | None:
    """Extract the resolved :class:`TenantContext` from the GraphQL context.

    Mirrors the extraction approach used by
    :class:`~finops_api.graphql_schema.TenantContextRequired`: the context is a
    plain dict for the FastAPI integration, but an attribute-style context is
    also tolerated so the guard stays integration-agnostic.

    Args:
        info: The Strawberry resolver info carrying the request context.

    Returns:
        The resolved :class:`TenantContext`, or ``None`` when authentication
        did not produce one.
    """
    context = info.context
    if context is None:
        return None
    if isinstance(context, dict):
        return context.get("tenant_context")
    return getattr(context, "tenant_context", None)


class ScopeRequired(strawberry.BasePermission):
    """Field permission requiring a fixed set of ``Operation_Scope``s.

    This permission runs ahead of a guarded resolver, after authentication and
    the BOLA boundary. It grants access only when every required scope provided
    at construction is present in the resolved
    :class:`~finops_api.auth.TenantContext`'s ``scopes`` (deny-by-default,
    Requirement 1.5). Otherwise it raises an :data:`Authorization_Error` — a
    :class:`graphql.GraphQLError` that strawberry surfaces as a GraphQL error
    response *without* invoking the resolver — in two cases:

    * **Missing authorization** (``UNAUTHENTICATED``): no :class:`TenantContext`
      was resolved by the Auth_Guard for this request.
    * **Insufficient scope** (``FORBIDDEN``): at least one required scope is
      absent from the resolved context's ``scopes`` (Requirements 1.2, 1.3).

    The required scopes are captured as an immutable per-instance tuple at
    construction, and the guard raises inside ``has_permission`` rather than
    mutating per-instance state, so the shared instance is safe under concurrent
    async requests (mirroring :class:`TenantContextRequired`).
    """

    # Used only as a fallback; the concrete errors are raised directly below.
    message = "Insufficient scope"

    def __init__(self, *required_scopes: str) -> None:
        """Capture the required scopes as an immutable per-instance tuple.

        Args:
            *required_scopes: The ``Operation_Scope``s a caller must all hold
                for the guarded field to resolve. An empty set permits any
                authenticated request (no scope is required).
        """
        self._required_scopes: tuple[str, ...] = tuple(required_scopes)

    def __call__(self, *args: Any, **kwargs: Any) -> "ScopeRequired":
        """Return this already-configured guard when invoked as a factory.

        Strawberry's ``permission_classes`` treats each entry as a zero-argument
        callable and instantiates it via ``permission_class()``. Because scope
        guards must be constructed with their required scopes
        (``ScopeRequired(*scopes)``), an entry is a *configured instance* rather
        than a class. Making the instance callable and returning ``self`` lets
        it satisfy that protocol without losing its captured scopes, while still
        supporting direct ``has_permission`` use in tests.
        """
        return self

    def has_permission(
        self, source: Any, info: strawberry.Info, **kwargs: Any
    ) -> bool:
        """Enforce the required scopes before the guarded resolver runs.

        Args:
            source: The parent value (unused for root operations).
            info: Resolver info carrying the request context.
            **kwargs: The operation arguments (unused by the scope check).

        Returns:
            ``True`` when every required scope is present in the resolved
            context's ``scopes`` and the request may proceed to the resolver.

        Raises:
            GraphQLError: ``UNAUTHENTICATED`` when no tenant context is present;
                ``FORBIDDEN`` when any required scope is missing. In both cases
                the resolver is not invoked and no domain data is returned.
        """
        tenant_context = _tenant_context_from_info(info)
        if tenant_context is None:
            raise GraphQLError(
                "Missing authorization: no tenant context was resolved",
                extensions={"code": "UNAUTHENTICATED"},
            )

        granted = set(tenant_context.scopes)
        if not all(scope in granted for scope in self._required_scopes):
            raise GraphQLError(
                "Authorization failure: required scope is not granted",
                extensions={"code": "FORBIDDEN"},
            )

        return True
