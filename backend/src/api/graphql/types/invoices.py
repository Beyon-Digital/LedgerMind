from __future__ import annotations

from datetime import date, datetime
from decimal import Decimal
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.invoice_models import InvoiceModel

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="A single line item on an invoice.")
class InvoiceLineItem:
    description: str
    quantity: Decimal
    unit_price: Decimal
    amount: Decimal


@strawberry.type(description="A customer or vendor invoice.")
class Invoice(relay.Node):
    id: relay.NodeID[str]
    entity_id: str
    invoice_number: str
    counterparty: str
    issue_date: date
    due_date: date
    subtotal: Decimal
    tax_amount: Decimal
    total: Decimal
    paid_amount: Decimal
    currency: str
    status: str
    notes: str | None
    created_at: datetime
    updated_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[Invoice]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[Invoice] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(InvoiceModel).where(InvoiceModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"Invoice {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: InvoiceModel) -> Invoice:
        return cls(
            id=row.id,
            entity_id=row.entity_id,
            invoice_number=row.invoice_number,
            counterparty=row.counterparty,
            issue_date=row.issue_date,
            due_date=row.due_date,
            subtotal=row.subtotal,
            tax_amount=row.tax_amount,
            total=row.total,
            paid_amount=row.paid_amount,
            currency=row.currency,
            status=row.status,
            notes=row.notes,
            created_at=row.created_at,
            updated_at=row.updated_at,
        )
