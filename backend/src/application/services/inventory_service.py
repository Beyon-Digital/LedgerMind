from __future__ import annotations

from decimal import Decimal
from uuid import uuid4

from sqlalchemy import select

from domain.inventory.aggregates import InventoryItemAggregate
from infrastructure.database.models.inventory_models import InventoryItemModel


class InventoryService:
    def __init__(self, db) -> None:
        self._db = db

    async def list_items(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(select(InventoryItemModel).where(InventoryItemModel.org_id == org_id, InventoryItemModel.entity_id == entity_id).order_by(InventoryItemModel.created_at.desc()))).scalars().all()
            return [self._serialize(row) for row in rows]

    async def receive(self, *, org_id: str, entity_id: str, sku: str, name: str, quantity: int, unit_cost: Decimal, currency: str = 'USD') -> dict:
        async with self._db.session() as session:
            row = (await session.execute(select(InventoryItemModel).where(InventoryItemModel.org_id == org_id, InventoryItemModel.entity_id == entity_id, InventoryItemModel.sku == sku))).scalar_one_or_none()
            if row is None:
                aggregate = InventoryItemAggregate()
                aggregate.receive(quantity, unit_cost)
                row = InventoryItemModel(
                    id=str(uuid4()),
                    org_id=org_id,
                    entity_id=entity_id,
                    sku=sku,
                    name=name,
                    quantity=aggregate.quantity,
                    fifo_layers=[{'quantity': qty, 'unit_cost': str(cost)} for qty, cost in aggregate.fifo_layers],
                    unit_cost=unit_cost.quantize(Decimal('0.01')),
                    total_value=(Decimal(quantity) * unit_cost).quantize(Decimal('0.01')),
                    currency=currency,
                )
                session.add(row)
            else:
                aggregate = InventoryItemAggregate(quantity=row.quantity, fifo_layers=[(int(layer['quantity']), Decimal(str(layer['unit_cost']))) for layer in (row.fifo_layers or [])])
                aggregate.receive(quantity, unit_cost)
                row.name = name
                row.quantity = aggregate.quantity
                row.fifo_layers = [{'quantity': qty, 'unit_cost': str(cost)} for qty, cost in aggregate.fifo_layers]
                row.total_value = sum((Decimal(layer['quantity']) * Decimal(str(layer['unit_cost'])) for layer in row.fifo_layers), Decimal('0')).quantize(Decimal('0.01'))
                row.unit_cost = (row.total_value / Decimal(row.quantity)).quantize(Decimal('0.01')) if row.quantity else Decimal('0.00')
            await session.commit()
            await session.refresh(row)
            return self._serialize(row)

    async def issue(self, org_id: str, item_id: str, quantity: int) -> dict:
        async with self._db.session() as session:
            row = (await session.execute(select(InventoryItemModel).where(InventoryItemModel.id == item_id, InventoryItemModel.org_id == org_id))).scalar_one_or_none()
            if row is None:
                raise ValueError('Inventory item not found')
            aggregate = InventoryItemAggregate(quantity=row.quantity, fifo_layers=[(int(layer['quantity']), Decimal(str(layer['unit_cost']))) for layer in (row.fifo_layers or [])])
            total_cost = aggregate.issue(quantity)
            row.quantity = aggregate.quantity
            row.fifo_layers = [{'quantity': qty, 'unit_cost': str(cost)} for qty, cost in aggregate.fifo_layers]
            row.total_value = sum((Decimal(layer['quantity']) * Decimal(str(layer['unit_cost'])) for layer in row.fifo_layers), Decimal('0')).quantize(Decimal('0.01'))
            row.unit_cost = (row.total_value / Decimal(row.quantity)).quantize(Decimal('0.01')) if row.quantity else Decimal('0.00')
            await session.commit()
            await session.refresh(row)
            payload = self._serialize(row)
            payload['issuedCost'] = {'amount': f'{total_cost:.2f}', 'currency': row.currency}
            return payload

    def _serialize(self, row: InventoryItemModel) -> dict:
        return {
            'id': row.id,
            'sku': row.sku,
            'name': row.name,
            'quantity': row.quantity,
            'unitCost': {'amount': f'{Decimal(str(row.unit_cost or 0)):.2f}', 'currency': row.currency},
            'totalValue': {'amount': f'{Decimal(str(row.total_value or 0)):.2f}', 'currency': row.currency},
            'entityId': row.entity_id,
        }
