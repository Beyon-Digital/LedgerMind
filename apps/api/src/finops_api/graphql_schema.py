"""Strawberry GraphQL schema stub for the inbound adapter perimeter.

This module mirrors the PRD §3.1 perimeter contract as a *stub* GraphQL surface
served at ``POST /graphql``. It exposes the ``Query`` operations
(``getAccountBalances``, ``getTransactionLedger``, ``getPrivateDocumentUrl``)
and the ``Mutation`` operations (``bookManualJournalEntry``,
``overrideAiReconciliation``) with the exact field shapes the client will
integrate against before any business logic exists.

Two contract invariants are enforced here:

1. **Monetary fields are strings.** Every monetary field
   (:attr:`AccountBalance.balance`, :attr:`LedgerEntry.debits`,
   :attr:`LedgerEntry.credits`, :attr:`JournalLineInput.debit_amount`,
   :attr:`JournalLineInput.credit_amount`) is typed as the GraphQL ``String``
   scalar and returned verbatim — no float parsing, rounding, or numeric
   conversion — to avoid IEEE-754 decimal corruption (Requirements 6.5, 6.6).

2. **Tenant-context perimeter (BOLA).** Every operation that accepts a
   ``tenantId`` argument is guarded by :class:`TenantContextRequired`, which
   runs *before* the resolver. The guard rejects the operation (and never
   invokes the resolver) when no :class:`~finops_api.auth.TenantContext` was
   resolved by the Auth_Guard, or when the supplied ``tenantId`` does not match
   the resolved context's ``tenant_id`` (Requirements 6.2, 6.3, 6.4).
"""

from __future__ import annotations

import uuid
from typing import TYPE_CHECKING, Any

import strawberry
from graphql import GraphQLError

from .auth import TenantContext
from .db.config import EngineRegistry
from .graphql.permissions import REQUIRED_SCOPES, ScopeRequired

if TYPE_CHECKING:
    from sqlalchemy.ext.asyncio import AsyncEngine

__all__ = [
    "schema",
    "TenantContextRequired",
    "AccountBalance",
    "LedgerEntry",
    "LedgerResult",
    "SecureUrlResult",
    "TransactionStatus",
    "ReconciliationStatus",
    "JournalEntryInput",
    "JournalLineInput",
    "ReconciliationOverrideInput",
    "Query",
    "Mutation",
    "RootQuery",
    "RootMutation",
]


# --------------------------------------------------------------------------- #
# Tenant-context perimeter guard
# --------------------------------------------------------------------------- #
def _tenant_context_from_info(info: strawberry.Info) -> TenantContext | None:
    """Extract the resolved :class:`TenantContext` from the GraphQL context.

    The context is populated by the ``context_getter`` wired into the
    :class:`~strawberry.fastapi.GraphQLRouter` (see ``main.py``). It is a plain
    dict for the FastAPI integration, but this helper also tolerates an
    attribute-style context so the schema stays integration-agnostic.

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


def _registry_from_info(info: strawberry.Info) -> EngineRegistry | None:
    """Extract the spec-1 :class:`EngineRegistry` from the GraphQL context.

    The registry is injected by the ``context_getter`` wired into the
    :class:`~strawberry.fastapi.GraphQLRouter` (see ``main.py``), so DB-backed
    resolvers can open a tenant-scoped connection via ``resolve_connection``.
    Tolerates both a dict context (the FastAPI integration) and an
    attribute-style context so the schema stays integration-agnostic.

    Args:
        info: The Strawberry resolver info carrying the request context.

    Returns:
        The injected :class:`EngineRegistry`, or ``None`` when none was wired.
    """
    context = info.context
    if context is None:
        return None
    if isinstance(context, dict):
        return context.get("registry")
    return getattr(context, "registry", None)


def _catalog_from_info(info: strawberry.Info) -> "AsyncEngine | None":
    """Extract the ``Global_Catalog`` engine from the GraphQL context.

    Injected alongside the registry by the ``context_getter`` (see ``main.py``)
    and passed to ``resolve_connection`` to resolve the tenant route.

    Args:
        info: The Strawberry resolver info carrying the request context.

    Returns:
        The injected ``Global_Catalog`` :class:`~sqlalchemy.ext.asyncio.AsyncEngine`,
        or ``None`` when none was wired.
    """
    context = info.context
    if context is None:
        return None
    if isinstance(context, dict):
        return context.get("catalog")
    return getattr(context, "catalog", None)


class TenantContextRequired(strawberry.BasePermission):
    """Field permission enforcing the tenant-context boundary before resolving.

    This permission runs ahead of any ``tenantId``-bearing resolver. It raises a
    :class:`graphql.GraphQLError` — which strawberry surfaces as a GraphQL error
    response *without* invoking the resolver — in two cases:

    * **Missing authorization** (``UNAUTHENTICATED``): no :class:`TenantContext`
      was resolved by the Auth_Guard for this request (Requirement 6.3).
    * **Tenant mismatch** (``FORBIDDEN``): the operation's ``tenantId`` argument
      does not equal the resolved context's ``tenant_id`` (Requirement 6.4).

    Raising inside ``has_permission`` (rather than mutating per-instance state)
    keeps the guard correct under concurrent async requests, since the shared
    permission instance carries no request-scoped data.
    """

    # Used only as a fallback; the concrete errors are raised directly below.
    message = "Authentication required"

    def has_permission(
        self, source: Any, info: strawberry.Info, **kwargs: Any
    ) -> bool:
        """Validate the tenant context before the guarded resolver runs.

        Args:
            source: The parent value (unused for root operations).
            info: Resolver info carrying the request context.
            **kwargs: The operation arguments; ``tenant_id`` is the camelCased
                ``tenantId`` argument resolved by strawberry.

        Returns:
            ``True`` when the request is authorized to proceed to the resolver.

        Raises:
            GraphQLError: ``UNAUTHENTICATED`` when no tenant context is present;
                ``FORBIDDEN`` when the ``tenantId`` argument mismatches the
                resolved context. In both cases the resolver is not invoked.
        """
        tenant_context = _tenant_context_from_info(info)
        if tenant_context is None:
            raise GraphQLError(
                "Missing authorization: no tenant context was resolved",
                extensions={"code": "UNAUTHENTICATED"},
            )

        # ``tenantId`` is exposed to clients in camelCase but arrives here under
        # its python name. Compare as strings so the ID scalar and the context's
        # ``tenant_id`` string compare faithfully.
        tenant_id = kwargs.get("tenant_id")
        if tenant_id is not None and str(tenant_id) != str(tenant_context.tenant_id):
            raise GraphQLError(
                "Authorization failure: tenantId does not match the "
                "authenticated tenant context",
                extensions={"code": "FORBIDDEN"},
            )

        return True


# --------------------------------------------------------------------------- #
# Output types (PRD §3.1) — monetary fields are String, returned verbatim
# --------------------------------------------------------------------------- #
@strawberry.type
class AccountBalance:
    """A single account's balance. ``balance`` is a string-encoded decimal."""

    account_id: strawberry.ID
    account_number: str
    account_name: str
    balance: str  # string-encoded decimal — never parsed to float


@strawberry.type
class LedgerEntry:
    """A posted ledger entry. ``debits``/``credits`` are string-encoded."""

    id: strawberry.ID
    posted_at: str
    description: str
    debits: str  # string-encoded decimal — never parsed to float
    credits: str  # string-encoded decimal — never parsed to float


@strawberry.type
class LedgerResult:
    """A page of ledger entries with a total count for cursor pagination."""

    total_count: int
    entries: list[LedgerEntry]


@strawberry.type
class SecureUrlResult:
    """A time-bounded authorized URL for a private document."""

    document_id: strawberry.ID
    authorized_url: str
    expires_at: str


@strawberry.type
class TransactionStatus:
    """The outcome of a command forwarded toward the ledger core."""

    success: bool
    aggregate_version: int
    error_details: str | None = None


@strawberry.type
class ReconciliationStatus:
    """The outcome of an AI-reconciliation override."""

    success: bool
    reconciled_at: str


# --------------------------------------------------------------------------- #
# Input types (PRD §3.1) — monetary fields are String
# --------------------------------------------------------------------------- #
@strawberry.input
class JournalLineInput:
    """A single journal line. Amounts are string-encoded decimals."""

    account_number: str
    debit_amount: str  # string-encoded decimal — never parsed to float
    credit_amount: str  # string-encoded decimal — never parsed to float


@strawberry.input
class JournalEntryInput:
    """A manual journal entry composed of balanced lines."""

    description: str
    value_date: str
    lines: list[JournalLineInput]


@strawberry.input
class ReconciliationOverrideInput:
    """An operator override pairing a bank transaction with a system entity."""

    bank_transaction_id: uuid.UUID
    matched_system_entity_id: uuid.UUID
    override_reason: str


# --------------------------------------------------------------------------- #
# Root Query / Mutation
# --------------------------------------------------------------------------- #
@strawberry.type
class Query:
    """The perimeter ``Query`` surface mirroring PRD §3.1.

    All operations accept a ``tenantId`` and are guarded by
    :class:`TenantContextRequired`, so a resolver only runs once the request is
    authenticated and its ``tenantId`` matches the resolved tenant context.
    """

    @strawberry.field(
        permission_classes=[
            TenantContextRequired,
            ScopeRequired(*REQUIRED_SCOPES["getAccountBalances"]),
        ]
    )
    async def get_account_balances(
        self, info: strawberry.Info, tenant_id: strawberry.ID
    ) -> list[AccountBalance]:
        """Return the authorized tenant's real chart-of-accounts balances.

        Authentication, the BOLA tenant boundary, and the deny-by-default
        ``ledger:read`` scope check all run (in that order) *before* this body
        via the field guards. The body delegates to
        :func:`~finops_api.graphql.resolvers_read.resolve_account_balances`,
        which reads ``chart_of_accounts`` over a tenant-scoped connection and
        renders every ``balance`` as an exact-decimal ``Monetary_String``.
        """
        from .graphql.resolvers_read import resolve_account_balances

        ctx = _tenant_context_from_info(info)
        registry = _registry_from_info(info)
        catalog = _catalog_from_info(info)
        return await resolve_account_balances(registry, catalog, ctx)

    @strawberry.field(
        permission_classes=[
            TenantContextRequired,
            ScopeRequired(*REQUIRED_SCOPES["getTransactionLedger"]),
        ]
    )
    async def get_transaction_ledger(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        limit: int,
        offset: int,
    ) -> LedgerResult:
        """Return one stable, exact-decimal page of the tenant's ledger.

        Guarded by authentication, the BOLA boundary, and the ``ledger:read``
        scope check before this body runs. Delegates to
        :func:`~finops_api.graphql.resolvers_read.resolve_transaction_ledger`,
        which rejects negative ``limit``/``offset`` before any read, computes the
        full ``total_count``, and renders ``debits``/``credits`` as exact
        ``Monetary_String``s.
        """
        from .graphql.resolvers_read import resolve_transaction_ledger

        ctx = _tenant_context_from_info(info)
        registry = _registry_from_info(info)
        catalog = _catalog_from_info(info)
        return await resolve_transaction_ledger(
            registry, catalog, ctx, limit, offset
        )

    @strawberry.field(
        permission_classes=[
            TenantContextRequired,
            ScopeRequired(*REQUIRED_SCOPES["getPrivateDocumentUrl"]),
        ]
    )
    async def get_private_document_url(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        document_id: strawberry.ID,
    ) -> SecureUrlResult:
        """Return a short-lived authorized URL for an owned private document.

        Guarded by authentication, the BOLA boundary, and the ``ledger:read``
        scope check before this body runs. Delegates to
        :func:`~finops_api.vault.document_vault.resolve_private_document_url`,
        which verifies per-tenant ownership over a tenant-scoped connection and
        mints a read-only, single-blob, 15-minute SAS — raising an
        ``Authorization_Error`` (issuing no URL) when the document is not owned
        by the requesting tenant.
        """
        from .vault.document_vault import resolve_private_document_url

        ctx = _tenant_context_from_info(info)
        registry = _registry_from_info(info)
        catalog = _catalog_from_info(info)
        return await resolve_private_document_url(
            registry, catalog, ctx, document_id
        )


@strawberry.type
class Mutation:
    """The perimeter ``Mutation`` surface mirroring PRD §3.1.

    All operations accept a ``tenantId`` and are guarded by
    :class:`TenantContextRequired`. The handlers are stubs; the
    ``bookManualJournalEntry`` gRPC forwarding path is wired in a later task.
    """

    @strawberry.mutation(
        permission_classes=[
            TenantContextRequired,
            ScopeRequired(*REQUIRED_SCOPES["bookManualJournalEntry"]),
        ]
    )
    def book_manual_journal_entry(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        input: JournalEntryInput,
    ) -> TransactionStatus:
        """Book a manual journal entry by forwarding it to the ledger core.

        Authentication, the BOLA tenant boundary, and the deny-by-default
        ``ledger:write`` scope check all run *before* this body via the field
        guards. The body delegates to
        :func:`~finops_api.graphql.resolvers_command.resolve_book_manual_journal_entry`,
        which serializes the entry verbatim (string-encoded amounts, no float
        parsing) into the gRPC ``raw_json_payload``, forwards a
        ``CommitTransaction`` RPC, and maps the response onto a
        :class:`TransactionStatus`. A ledger rejection, the 5-second deadline,
        or a transport failure each surface as ``success = False`` with non-null
        ``error_details`` — this resolver never raises.
        """
        from .graphql.resolvers_command import resolve_book_manual_journal_entry

        ctx = _tenant_context_from_info(info)
        return resolve_book_manual_journal_entry(ctx, input)

    @strawberry.mutation(
        permission_classes=[
            TenantContextRequired,
            ScopeRequired(*REQUIRED_SCOPES["overrideAiReconciliation"]),
        ]
    )
    async def override_ai_reconciliation(
        self,
        info: strawberry.Info,
        tenant_id: strawberry.ID,
        input: ReconciliationOverrideInput,
    ) -> ReconciliationStatus:
        """Record/forward an AI-reconciliation override at the perimeter.

        Authentication, the BOLA tenant boundary, and the deny-by-default
        ``invoice:approve`` scope check all run *before* this body via the field
        guards. The body delegates to
        :func:`~finops_api.graphql.resolvers_command.resolve_override_ai_reconciliation`,
        which records/forwards a ``RECONCILIATION_OVERRIDE`` command (no AI
        matching) and returns a :class:`ReconciliationStatus`, degrading a
        recording/forwarding failure to ``success = False`` rather than raising.
        """
        from .graphql.resolvers_command import resolve_override_ai_reconciliation

        ctx = _tenant_context_from_info(info)
        return await resolve_override_ai_reconciliation(ctx, input)


# --------------------------------------------------------------------------- #
# Copilot operations (spec 5) merged onto the perimeter Query/Mutation
# --------------------------------------------------------------------------- #
# Imported here — *after* the perimeter ``Query``/``Mutation`` and the shared
# guard/status types are defined — so the copilot module can import those names
# back without a circular-import failure. Merging the copilot fields via
# strawberry type inheritance leaves the existing perimeter fields (and the
# ``/ws/chat`` human-messaging contract) untouched while exposing the copilot
# operations on the single assembled schema (Req 6.6, 14.1).
from .copilot.graphql import CopilotMutation, CopilotQuery  # noqa: E402


@strawberry.type
class RootQuery(Query, CopilotQuery):
    """The assembled root ``Query``: perimeter reads plus copilot reads."""


@strawberry.type
class RootMutation(Mutation, CopilotMutation):
    """The assembled root ``Mutation``: perimeter commands plus copilot operations."""


#: The assembled GraphQL schema mounted at ``POST /graphql`` by ``main.py``.
schema = strawberry.Schema(query=RootQuery, mutation=RootMutation)
