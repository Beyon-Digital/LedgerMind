"""The ``Grounding_Builder`` — tenant-scoped, resolver-sourced grounding.

This module assembles a read-only :class:`GroundingContext` for a single
validated :class:`~finops_api.auth.TenantContext`. It is the *only* place the
copilot reads a tenant's financial data for prompting, and it reads it
**exclusively** through the spec-1 ``Connection_Resolver``
(:func:`~finops_api.db.connection_resolver.resolve_connection`).

Three cross-cutting invariants drive the design (see ``design.md`` Component 4):

* **Tenant isolation is absolute** (Req 3.1, 3.2, 3.4). Every read goes through
  ``resolve_connection(registry, catalog, ctx)``; the resolver binds a
  ``schema_translate_map = {None: schema}`` (pool) or a dedicated silo engine,
  so unqualified template-table reads can only touch the acting tenant's
  schema. No schema or connection is ever derived from a client-supplied value
  other than the validated ``ctx``.
* **Money is exact decimal, never binary float** (Req 14.3). Monetary columns
  are read as Python :class:`~decimal.Decimal` (asyncpg ``NUMERIC`` mapping) and
  carried as ``Monetary_String`` values preserving four fractional digits. No
  monetary value ever passes through :class:`float`.
* **Fail closed** (Req 3.6). If the resolver fails to return a connection (an
  unknown tenant or a misconfigured silo), :func:`build_grounding` raises
  :class:`~finops_api.copilot.errors.GroundingUnavailableError` and yields no
  context — producing no advisory output downstream.

The :meth:`GroundingContext.render` method produces a **deterministic** textual
snapshot suitable for a DSPy input field: identical grounding always renders to
identical text, so capability behavior is reproducible under a ``Mock_LM``.
"""

from __future__ import annotations

import uuid
from dataclasses import dataclass, field
from decimal import Decimal
from typing import TYPE_CHECKING

from sqlalchemy import select

from finops_api.auth import TenantContext
from finops_api.db.connection_resolver import resolve_connection
from finops_api.db.errors import SiloRoutingError, TenantResolutionError
from finops_api.db.tables import chart_of_accounts, events, projected_ledger_entries

from .errors import GroundingUnavailableError

if TYPE_CHECKING:  # pragma: no cover - typing only
    from sqlalchemy.ext.asyncio import AsyncConnection, AsyncEngine

    from finops_api.db.config import EngineRegistry

__all__ = [
    "Monetary_String",
    "AccountSnapshot",
    "LedgerEntrySnapshot",
    "EventSnapshot",
    "GroundingOptions",
    "GroundingContext",
    "build_grounding",
]

#: An exact, string-encoded decimal monetary value (e.g. ``"1200.0000"``),
#: matching spec-1's ``NUMERIC(28,4)`` ⇄ ``Decimal`` boundary. Never a binary
#: floating-point value (Req 14.3).
Monetary_String = str

#: The exact number of fractional digits every ``Monetary_String`` preserves,
#: matching the ``NUMERIC(28, 4)`` scale of every monetary column.
_MONETARY_QUANTUM = Decimal("0.0001")

# Default caps on how many rows enter a grounding snapshot. They bound prompt
# size deterministically; ``GroundingOptions`` can override them per request.
_DEFAULT_MAX_ACCOUNTS = 200
_DEFAULT_MAX_LEDGER_ENTRIES = 100
_DEFAULT_MAX_RECENT_EVENTS = 50


def _format_monetary(value: Decimal | None) -> Monetary_String | None:
    """Render a ``Decimal`` amount as a four-digit ``Monetary_String``.

    The value originates from a ``NUMERIC(28, 4)`` column read as a
    :class:`~decimal.Decimal`; it is quantized to exactly four fractional digits
    and stringified **without** ever constructing a :class:`float` (Req 14.3).

    Args:
        value: The exact decimal amount, or ``None`` for a NULL column.

    Returns:
        The four-fractional-digit string (e.g. ``"1200.0000"``), or ``None``
        when ``value`` is ``None``.
    """
    if value is None:
        return None
    # ``quantize`` keeps the operation entirely within Decimal arithmetic, so no
    # binary-float rounding is ever introduced.
    return str(value.quantize(_MONETARY_QUANTUM))


@dataclass(frozen=True)
class AccountSnapshot:
    """A single chart-of-accounts row in the grounding snapshot.

    Attributes:
        id: The account's UUID (string form).
        account_number: The account's external number/code.
        account_name: The human-readable account name.
        account_type: The account classification (e.g. ``ASSET``).
        balance: The current balance as an exact ``Monetary_String`` (Req 14.3).
        is_active: Whether the account is active.
    """

    id: str
    account_number: str
    account_name: str
    account_type: str
    balance: Monetary_String
    is_active: bool


@dataclass(frozen=True)
class LedgerEntrySnapshot:
    """A single projected ledger entry in the grounding snapshot.

    Attributes:
        id: The entry's UUID (string form).
        account_id: The account the entry posts against (string form).
        journal_entry_id: The owning journal entry's UUID (string form).
        debit_amount: The debit as an exact ``Monetary_String`` (Req 14.3).
        credit_amount: The credit as an exact ``Monetary_String`` (Req 14.3).
        description: The free-text description, if any.
        posted_at: The ISO-8601 posting timestamp.
    """

    id: str
    account_id: str
    journal_entry_id: str
    debit_amount: Monetary_String
    credit_amount: Monetary_String
    description: str | None
    posted_at: str


@dataclass(frozen=True)
class EventSnapshot:
    """A single recent event in the grounding snapshot.

    Carries no monetary value (the event payload is opaque here); it provides
    recent activity context only.

    Attributes:
        event_id: The event's UUID (string form).
        aggregate_type: The aggregate the event belongs to.
        aggregate_id: The aggregate's UUID (string form).
        version: The event's version within its aggregate.
        event_type: The event's type label.
        created_at: The ISO-8601 creation timestamp.
    """

    event_id: str
    aggregate_type: str
    aggregate_id: str
    version: int
    event_type: str
    created_at: str


@dataclass(frozen=True)
class GroundingOptions:
    """Caps on how many rows of each kind enter the grounding snapshot.

    Bounding the row counts keeps the rendered prompt size deterministic and
    predictable. Defaults are conservative; callers may raise them per request.

    Attributes:
        max_accounts: Maximum chart-of-accounts rows to include.
        max_ledger_entries: Maximum projected ledger entries to include.
        max_recent_events: Maximum most-recent events to include.
    """

    max_accounts: int = _DEFAULT_MAX_ACCOUNTS
    max_ledger_entries: int = _DEFAULT_MAX_LEDGER_ENTRIES
    max_recent_events: int = _DEFAULT_MAX_RECENT_EVENTS


@dataclass(frozen=True)
class GroundingContext:
    """A read-only, tenant-scoped snapshot of a tenant's financial data.

    Assembled exclusively through the ``Connection_Resolver`` for one
    :class:`TenantContext`, this is the trusted ``grounding`` input supplied to
    every DSPy module. All monetary fields are ``Monetary_String`` values; the
    snapshot contains only rows resident in the acting tenant's schema.

    Attributes:
        tenant_id: The acting tenant identifier the snapshot was built for.
        accounts: The chart-of-accounts snapshot rows.
        ledger_entries: The projected ledger entry snapshot rows.
        recent_events: The most-recent event snapshot rows.
    """

    tenant_id: str
    accounts: list[AccountSnapshot] = field(default_factory=list)
    ledger_entries: list[LedgerEntrySnapshot] = field(default_factory=list)
    recent_events: list[EventSnapshot] = field(default_factory=list)

    def render(self) -> str:
        """Render a deterministic textual snapshot for a DSPy input field.

        The output is a stable, line-oriented representation: the same grounding
        always renders to byte-identical text (the rows are already ordered
        deterministically by the queries that built them), so capability outputs
        are reproducible under a ``Mock_LM``. The text is *data* — it is bound to
        a declared ``InputField`` and never merged into a module instruction.

        Returns:
            A deterministic multi-section string describing the tenant's
            accounts, ledger entries, and recent events.
        """
        lines: list[str] = [f"TENANT: {self.tenant_id}"]

        lines.append(f"ACCOUNTS ({len(self.accounts)}):")
        for account in self.accounts:
            active = "active" if account.is_active else "inactive"
            lines.append(
                f"- [{account.account_number}] {account.account_name} "
                f"({account.account_type}) balance={account.balance} {active}"
            )

        lines.append(f"LEDGER_ENTRIES ({len(self.ledger_entries)}):")
        for entry in self.ledger_entries:
            description = entry.description if entry.description is not None else ""
            lines.append(
                f"- {entry.posted_at} account={entry.account_id} "
                f"journal={entry.journal_entry_id} "
                f"debit={entry.debit_amount} credit={entry.credit_amount} "
                f"{description}".rstrip()
            )

        lines.append(f"RECENT_EVENTS ({len(self.recent_events)}):")
        for event in self.recent_events:
            lines.append(
                f"- {event.created_at} {event.aggregate_type}"
                f"#{event.aggregate_id} v{event.version} {event.event_type}"
            )

        return "\n".join(lines)


def _to_str(value: object) -> str:
    """Render a value (typically a :class:`uuid.UUID`) as a stable string."""
    if isinstance(value, uuid.UUID):
        return str(value)
    return str(value)


def _isoformat(value: object) -> str:
    """Render a timestamp value deterministically as ISO-8601 text."""
    isoformat = getattr(value, "isoformat", None)
    if callable(isoformat):
        return isoformat()
    return str(value)


async def _read_accounts(
    connection: AsyncConnection, limit: int
) -> list[AccountSnapshot]:
    """Read the acting tenant's chart of accounts in deterministic order."""
    query = (
        select(
            chart_of_accounts.c.id,
            chart_of_accounts.c.account_number,
            chart_of_accounts.c.account_name,
            chart_of_accounts.c.account_type,
            chart_of_accounts.c.current_balance,
            chart_of_accounts.c.is_active,
        )
        .order_by(chart_of_accounts.c.account_number, chart_of_accounts.c.id)
        .limit(limit)
    )
    result = await connection.execute(query)
    return [
        AccountSnapshot(
            id=_to_str(row.id),
            account_number=row.account_number,
            account_name=row.account_name,
            account_type=row.account_type,
            # The DB column is NUMERIC(28,4) → Decimal; carried as a string.
            balance=_format_monetary(row.current_balance) or "0.0000",
            is_active=bool(row.is_active),
        )
        for row in result
    ]


async def _read_ledger_entries(
    connection: AsyncConnection, limit: int
) -> list[LedgerEntrySnapshot]:
    """Read the acting tenant's projected ledger entries, most recent first."""
    query = (
        select(
            projected_ledger_entries.c.id,
            projected_ledger_entries.c.account_id,
            projected_ledger_entries.c.journal_entry_id,
            projected_ledger_entries.c.debit_amount,
            projected_ledger_entries.c.credit_amount,
            projected_ledger_entries.c.description,
            projected_ledger_entries.c.posted_at,
        )
        .order_by(
            projected_ledger_entries.c.posted_at.desc(),
            projected_ledger_entries.c.id,
        )
        .limit(limit)
    )
    result = await connection.execute(query)
    return [
        LedgerEntrySnapshot(
            id=_to_str(row.id),
            account_id=_to_str(row.account_id),
            journal_entry_id=_to_str(row.journal_entry_id),
            debit_amount=_format_monetary(row.debit_amount) or "0.0000",
            credit_amount=_format_monetary(row.credit_amount) or "0.0000",
            description=row.description,
            posted_at=_isoformat(row.posted_at),
        )
        for row in result
    ]


async def _read_recent_events(
    connection: AsyncConnection, limit: int
) -> list[EventSnapshot]:
    """Read the acting tenant's most recent events (newest first)."""
    query = (
        select(
            events.c.event_id,
            events.c.aggregate_type,
            events.c.aggregate_id,
            events.c.version,
            events.c.event_type,
            events.c.created_at,
        )
        .order_by(events.c.id.desc())
        .limit(limit)
    )
    result = await connection.execute(query)
    return [
        EventSnapshot(
            event_id=_to_str(row.event_id),
            aggregate_type=row.aggregate_type,
            aggregate_id=_to_str(row.aggregate_id),
            version=int(row.version),
            event_type=row.event_type,
            created_at=_isoformat(row.created_at),
        )
        for row in result
    ]


async def build_grounding(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    ctx: TenantContext,
    *,
    options: GroundingOptions | None = None,
) -> GroundingContext:
    """Assemble a tenant-scoped :class:`GroundingContext` via the resolver.

    Reads ``chart_of_accounts``, ``projected_ledger_entries``, and ``events``
    **only** through ``resolve_connection(registry, catalog, ctx)``. Because the
    resolver scopes the connection to the acting tenant's schema (pool) or silo
    database, every returned row is resident in that tenant's schema and no
    other (Req 3.1, 3.2, 3.4). Monetary values are carried as exact
    ``Monetary_String`` values with four fractional digits, never as
    :class:`float` (Req 14.3).

    Args:
        registry: The engine registry supplying pool/silo engines.
        catalog: The ``Global_Catalog`` engine used to resolve the tenant row.
        ctx: A :class:`TenantContext` already validated by ``get_tenant_context``.
        options: Optional caps on how many rows of each kind to include.

    Returns:
        The assembled :class:`GroundingContext` for ``ctx``.

    Raises:
        GroundingUnavailableError: If the ``Connection_Resolver`` fails to return
            a connection for ``ctx`` (an unknown tenant or a misconfigured silo).
            No context is returned (Req 3.6).
    """
    options = options if options is not None else GroundingOptions()

    try:
        async with resolve_connection(registry, catalog, ctx) as connection:
            accounts = await _read_accounts(connection, options.max_accounts)
            ledger_entries = await _read_ledger_entries(
                connection, options.max_ledger_entries
            )
            recent_events = await _read_recent_events(
                connection, options.max_recent_events
            )
    except (TenantResolutionError, SiloRoutingError) as exc:
        # Fail closed: a resolver failure yields no grounding and, downstream,
        # no advisory output and no command submission (Req 3.6).
        raise GroundingUnavailableError(ctx.tenant_id) from exc

    return GroundingContext(
        tenant_id=ctx.tenant_id,
        accounts=accounts,
        ledger_entries=ledger_entries,
        recent_events=recent_events,
    )
