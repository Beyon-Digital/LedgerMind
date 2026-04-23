from __future__ import annotations

from datetime import datetime
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.tax_models import TaxFilingModel

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="A tax filing record (BAS/VAT/GST/ITR/1040).")
class TaxFiling(relay.Node):
    id: relay.NodeID[str]
    org_id: str
    entity_id: str
    jurisdiction: str
    period_start: str
    period_end: str
    filing_type: str
    status: str
    filing_reference: str | None
    approver_id: str | None
    submitted_at: datetime | None
    created_at: datetime
    updated_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[TaxFiling]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[TaxFiling] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(TaxFilingModel).where(TaxFilingModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"TaxFiling {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: TaxFilingModel) -> TaxFiling:
        return cls(
            id=row.id,
            org_id=row.org_id,
            entity_id=row.entity_id,
            jurisdiction=row.jurisdiction,
            period_start=row.period_start,
            period_end=row.period_end,
            filing_type=row.filing_type,
            status=row.status,
            filing_reference=row.filing_reference,
            approver_id=row.approver_id,
            submitted_at=row.submitted_at,
            created_at=row.created_at,
            updated_at=row.updated_at,
        )


@strawberry.type(description="An upcoming tax deadline for a jurisdiction.")
class TaxDeadline:
    jurisdiction: str
    due_date: str
    filing_type: str
    description: str
