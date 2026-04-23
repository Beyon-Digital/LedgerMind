from __future__ import annotations

from datetime import date, datetime
from decimal import Decimal
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.ledger_models import (
    AccountReadModel,
    JournalEntryReadModel,
    JournalLineReadModel,
)

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="A chart-of-accounts entry for a legal entity.")
class Account(relay.Node):
    id: relay.NodeID[str]
    entity_id: str
    code: str
    name: str
    type: str
    parent_code: str | None
    balance: Decimal
    currency: str

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[Account]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[Account] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(AccountReadModel).where(AccountReadModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"Account {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: AccountReadModel) -> Account:
        return cls(
            id=row.id,
            entity_id=row.entity_id,
            code=row.code,
            name=row.name,
            type=row.type,
            parent_code=row.parent_code,
            balance=row.balance,
            currency=row.currency,
        )


@strawberry.type(description="A single line within a journal entry.")
class JournalLine(relay.Node):
    id: relay.NodeID[str]
    entry_id: str
    account_code: str
    account_name: str
    description: str | None
    debit: Decimal
    credit: Decimal

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[JournalLine]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[JournalLine] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(JournalLineReadModel).where(JournalLineReadModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"JournalLine {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: JournalLineReadModel) -> JournalLine:
        return cls(
            id=row.id,
            entry_id=row.entry_id,
            account_code=row.account_code,
            account_name=row.account_name,
            description=row.description,
            debit=row.debit,
            credit=row.credit,
        )


@strawberry.type(description="A double-entry journal entry.")
class JournalEntry(relay.Node):
    id: relay.NodeID[str]
    entity_id: str
    entry_date: date
    description: str
    status: str
    total_amount: Decimal
    currency: str
    reference: str | None
    created_by: str
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[JournalEntry]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[JournalEntry] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(JournalEntryReadModel).where(JournalEntryReadModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"JournalEntry {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: JournalEntryReadModel) -> JournalEntry:
        return cls(
            id=row.id,
            entity_id=row.entity_id,
            entry_date=row.entry_date,
            description=row.description,
            status=row.status,
            total_amount=row.total_amount,
            currency=row.currency,
            reference=row.reference,
            created_by=row.created_by,
            created_at=row.created_at,
        )
