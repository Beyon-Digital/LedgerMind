from __future__ import annotations

from datetime import date, datetime
from decimal import Decimal
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.reconciliation_models import (
    BankConnectionModel,
    BankTransactionModel,
)

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="A linked bank/financial institution connection.")
class BankConnection(relay.Node):
    id: relay.NodeID[str]
    entity_id: str
    provider: str
    status: str
    last_sync_at: datetime | None
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[BankConnection]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[BankConnection] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(BankConnectionModel).where(BankConnectionModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"BankConnection {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: BankConnectionModel) -> BankConnection:
        return cls(
            id=row.id,
            entity_id=row.entity_id,
            provider=row.provider,
            status=row.status,
            last_sync_at=row.last_sync_at,
            created_at=row.created_at,
        )


@strawberry.type(description="A single bank transaction imported from an open-banking feed.")
class BankTransaction(relay.Node):
    id: relay.NodeID[str]
    entity_id: str
    bank_connection_id: str | None
    date: date
    description: str
    amount: Decimal
    currency: str
    category: str | None
    reconciliation_status: str
    matched_entry_id: str | None
    created_at: datetime
    updated_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[BankTransaction]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[BankTransaction] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(BankTransactionModel).where(BankTransactionModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"BankTransaction {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: BankTransactionModel) -> BankTransaction:
        return cls(
            id=row.id,
            entity_id=row.entity_id,
            bank_connection_id=row.bank_connection_id,
            date=row.date,
            description=row.description,
            amount=row.amount,
            currency=row.currency,
            category=row.category,
            reconciliation_status=row.reconciliation_status,
            matched_entry_id=row.matched_entry_id,
            created_at=row.created_at,
            updated_at=row.updated_at,
        )
