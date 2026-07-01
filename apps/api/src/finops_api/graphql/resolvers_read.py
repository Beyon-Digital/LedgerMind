"""Read-side GraphQL query resolvers (account balances and the ledger).

This module backs the two ``Query`` operations of the inbound adapter perimeter
(PRD §3.1) with their real behaviour, both reading strictly inside a
tenant-scoped connection so no other tenant's rows are ever visible
(Requirements 2.5, 3.1):

* :func:`resolve_account_balances` reads the assumed read-only
  ``chart_of_accounts`` projection and maps each row to an
  :class:`~finops_api.graphql_schema.AccountBalance`. An empty table yields an
  empty list — never an error (Requirements 2.1, 2.2, 2.4).
* :func:`resolve_transaction_ledger` returns one cursor page of the
  ``projected_ledger_entries`` projection as a
  :class:`~finops_api.graphql_schema.LedgerResult` carrying the full
  ``total_count`` and the page's ``entries`` under a stable
  ``ORDER BY (posted_at, id)`` (Requirements 3.1–3.6). A negative ``limit`` or
  ``offset`` raises a validation error *before any read* (Requirement 3.7).

Two cross-cutting invariants drive this module:

1. **Money is exact decimal, never binary float.** Every monetary column
   (``current_balance``, ``debit_amount``, ``credit_amount``) is read as a
   ``Decimal`` (``asdecimal=True``) and handed directly to
   :func:`~finops_api.graphql.money.format_money`; no value is parsed into, or
   routed through, an IEEE-754 ``float`` (Requirements 2.3, 3.3, 12.1, 12.2).
2. **Tenant isolation is absolute.** Both queries run on the
   :func:`~finops_api.db.connection_resolver.resolve_connection` connection,
   whose ``schema_translate_map`` scopes the unqualified template table names to
   the requesting tenant's schema (or silo) alone (Requirements 2.5, 3.1).

Authentication, the BOLA tenant boundary, and the RBAC ``ledger:read`` scope
check are enforced by the field guards (``TenantContextRequired`` +
``ScopeRequired``) *before* either resolver body runs, so these functions assume
an already-authorized :class:`~finops_api.auth.TenantContext`.

**Chosen signatures.** Like the document-vault module, both functions need to
open a tenant-scoped connection, so they accept the spec-1 ``EngineRegistry``
and the ``Global_Catalog`` :class:`~sqlalchemy.ext.asyncio.AsyncEngine`
explicitly as their first two parameters (the same pair
:func:`resolve_connection` requires):

* ``resolve_account_balances(registry, catalog, ctx) -> list[AccountBalance]``
* ``resolve_transaction_ledger(registry, catalog, ctx, limit, offset) -> LedgerResult``
"""

from __future__ import annotations

import strawberry
from graphql import GraphQLError
from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncEngine

from ..auth import TenantContext
from ..db.config import EngineRegistry
from ..db.connection_resolver import resolve_connection
from ..db.tables import chart_of_accounts, projected_ledger_entries
from ..graphql_schema import AccountBalance, LedgerEntry, LedgerResult
from .money import format_money

__all__ = [
    "resolve_account_balances",
    "resolve_transaction_ledger",
]


def _pagination_error(field: str, value: int) -> GraphQLError:
    """Build the validation error raised for a negative ``limit``/``offset``.

    A :class:`graphql.GraphQLError` carrying ``code = "BAD_USER_INPUT"``, raised
    *before* any connection is opened or any read is performed so the rejection
    is observable as a pure input-validation failure (Requirement 3.7).

    Args:
        field: The offending argument name (``"limit"`` or ``"offset"``).
        value: The rejected negative value.

    Returns:
        The validation :class:`graphql.GraphQLError` to raise.
    """
    return GraphQLError(
        f"{field} must be non-negative, got {value}",
        extensions={"code": "BAD_USER_INPUT"},
    )


async def resolve_account_balances(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    ctx: TenantContext,
) -> list[AccountBalance]:
    """Return every account's current balance for the requesting tenant.

    Opens a tenant-scoped connection via
    :func:`~finops_api.db.connection_resolver.resolve_connection` and selects
    ``id, account_number, account_name, current_balance`` from the
    ``chart_of_accounts`` projection, mapping each row to an
    :class:`~finops_api.graphql_schema.AccountBalance` whose ``balance`` is the
    exact-decimal :func:`~finops_api.graphql.money.format_money` rendering of
    ``current_balance`` (Requirements 2.1, 2.2, 2.3). Because the connection is
    tenant-scoped, only that tenant's accounts are visible (Requirement 2.5). An
    empty table returns an empty list — never an error (Requirement 2.4).

    Args:
        registry: The spec-1 engine registry supplying the pool/silo engines.
        catalog: The ``Global_Catalog`` engine used to resolve the tenant route.
        ctx: The authenticated, BOLA/RBAC-authorized tenant context.

    Returns:
        A list of :class:`AccountBalance`, one per account, possibly empty.
    """
    query = select(
        chart_of_accounts.c.id,
        chart_of_accounts.c.account_number,
        chart_of_accounts.c.account_name,
        chart_of_accounts.c.current_balance,
    )

    async with resolve_connection(registry, catalog, ctx) as connection:
        result = await connection.execute(query)
        rows = result.all()

    return [
        AccountBalance(
            account_id=strawberry.ID(str(row.id)),
            account_number=row.account_number,
            account_name=row.account_name,
            balance=format_money(row.current_balance),
        )
        for row in rows
    ]


async def resolve_transaction_ledger(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    ctx: TenantContext,
    limit: int,
    offset: int,
) -> LedgerResult:
    """Return one stable, exact-decimal page of the tenant's ledger.

    Rejects a negative ``limit`` or ``offset`` with a ``BAD_USER_INPUT``
    validation error *before* opening any connection or performing any read
    (Requirement 3.7). Otherwise opens a tenant-scoped connection via
    :func:`~finops_api.db.connection_resolver.resolve_connection`, computes the
    full ``total_count`` with ``SELECT count(*)``, and fetches the requested page
    from ``projected_ledger_entries`` under a stable ``ORDER BY (posted_at, id)``
    with ``LIMIT``/``OFFSET`` (Requirements 3.2, 3.4, 3.5). Each row maps to a
    :class:`~finops_api.graphql_schema.LedgerEntry` whose ``debits``/``credits``
    are the exact-decimal :func:`~finops_api.graphql.money.format_money`
    renderings of ``debit_amount``/``credit_amount`` (Requirement 3.3). When
    ``offset >= total_count`` the page is empty but ``total_count`` remains
    accurate (Requirement 3.6). All reads run on the tenant-scoped connection so
    no other tenant's rows are visible (Requirement 3.1).

    Args:
        registry: The spec-1 engine registry supplying the pool/silo engines.
        catalog: The ``Global_Catalog`` engine used to resolve the tenant route.
        ctx: The authenticated, BOLA/RBAC-authorized tenant context.
        limit: The maximum number of entries to return; must be non-negative.
        offset: The number of leading entries to skip; must be non-negative.

    Returns:
        A :class:`LedgerResult` with the full ``total_count`` and the page's
        ``entries`` (possibly empty).

    Raises:
        GraphQLError: ``BAD_USER_INPUT`` when ``limit < 0`` or ``offset < 0``;
            raised before any read is performed.
    """
    # Validate first — before any connection is opened or any read is performed.
    if limit < 0:
        raise _pagination_error("limit", limit)
    if offset < 0:
        raise _pagination_error("offset", offset)

    count_query = select(func.count()).select_from(projected_ledger_entries)

    page_query = (
        select(
            projected_ledger_entries.c.id,
            projected_ledger_entries.c.posted_at,
            projected_ledger_entries.c.description,
            projected_ledger_entries.c.debit_amount,
            projected_ledger_entries.c.credit_amount,
        )
        .order_by(
            projected_ledger_entries.c.posted_at,
            projected_ledger_entries.c.id,
        )
        .limit(limit)
        .offset(offset)
    )

    async with resolve_connection(registry, catalog, ctx) as connection:
        total_count = await connection.scalar(count_query)
        result = await connection.execute(page_query)
        rows = result.all()

    entries = [
        LedgerEntry(
            id=strawberry.ID(str(row.id)),
            posted_at=row.posted_at.isoformat(),
            description=row.description,
            debits=format_money(row.debit_amount),
            credits=format_money(row.credit_amount),
        )
        for row in rows
    ]

    return LedgerResult(total_count=int(total_count or 0), entries=entries)
