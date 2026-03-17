from decimal import Decimal

from fastapi import APIRouter
from pydantic import BaseModel, Field

from domain.inventory.aggregates import InventoryItemAggregate

router = APIRouter(prefix="/inventory", tags=["inventory"])

_inventory: dict[str, InventoryItemAggregate] = {}


class ReceiveInventoryCommand(BaseModel):
    sku: str
    quantity: int = Field(gt=0)
    unit_cost: Decimal = Field(ge=Decimal("0"))


class IssueInventoryCommand(BaseModel):
    sku: str
    quantity: int = Field(gt=0)


@router.get("/health")
async def health() -> dict[str, str]:
    return {"module": "inventory", "status": "ok"}


@router.post("/receive")
async def receive_inventory(payload: ReceiveInventoryCommand) -> dict:
    item = _inventory.setdefault(payload.sku, InventoryItemAggregate())
    item.receive(payload.quantity, payload.unit_cost)
    return {"sku": payload.sku, "quantity": item.quantity}


@router.post("/issue")
async def issue_inventory(payload: IssueInventoryCommand) -> dict:
    item = _inventory.setdefault(payload.sku, InventoryItemAggregate())
    total_cost = item.issue(payload.quantity)
    return {"sku": payload.sku, "quantity": item.quantity, "total_cost": str(total_cost)}
