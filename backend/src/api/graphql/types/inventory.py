from __future__ import annotations

from datetime import datetime
from decimal import Decimal
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.inventory_models import InventoryItemModel

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="An inventory item / stock-keeping unit.")
class InventoryItem(relay.Node):
    id: relay.NodeID[str]
    entity_id: str
    sku: str
    name: str
    quantity: int
    unit_cost: Decimal
    total_value: Decimal
    currency: str
    created_at: datetime
    updated_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[InventoryItem]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[InventoryItem] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(InventoryItemModel).where(InventoryItemModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"InventoryItem {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: InventoryItemModel) -> InventoryItem:
        return cls(
            id=row.id,
            entity_id=row.entity_id,
            sku=row.sku,
            name=row.name,
            quantity=row.quantity,
            unit_cost=row.unit_cost,
            total_value=row.total_value,
            currency=row.currency,
            created_at=row.created_at,
            updated_at=row.updated_at,
        )
