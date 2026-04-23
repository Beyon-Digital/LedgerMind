from __future__ import annotations

from datetime import datetime
from decimal import Decimal
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.payroll_models import PayrollRunModel

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="A payroll run for a legal entity covering one period.")
class PayrollRun(relay.Node):
    id: relay.NodeID[str]
    entity_id: str
    period: str
    employee_count: int
    gross_total: Decimal
    tax_withheld: Decimal
    net_pay: Decimal
    currency: str
    status: str
    journal_entry_id: str | None
    created_at: datetime
    updated_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[PayrollRun]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[PayrollRun] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(PayrollRunModel).where(PayrollRunModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"PayrollRun {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: PayrollRunModel) -> PayrollRun:
        return cls(
            id=row.id,
            entity_id=row.entity_id,
            period=row.period,
            employee_count=row.employee_count,
            gross_total=row.gross_total,
            tax_withheld=row.tax_withheld,
            net_pay=row.net_pay,
            currency=row.currency,
            status=row.status,
            journal_entry_id=row.journal_entry_id,
            created_at=row.created_at,
            updated_at=row.updated_at,
        )
