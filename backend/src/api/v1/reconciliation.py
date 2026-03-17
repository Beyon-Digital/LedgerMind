from fastapi import APIRouter
from pydantic import BaseModel, Field

from application.commands.reconciliation_commands import ReconcileTransactionsHandler

router = APIRouter(prefix="/reconciliation", tags=["reconciliation"])


class ReconciliationCommand(BaseModel):
    unmatched_transaction_ids: list[str] = Field(default_factory=list)
    matched_transaction_ids: list[str] = Field(default_factory=list)


@router.get("/health")
async def health() -> dict[str, str]:
    return {"module": "reconciliation", "status": "ok"}


@router.post("/runs")
async def reconcile(payload: ReconciliationCommand) -> dict:
    handler = ReconcileTransactionsHandler()
    return await handler.handle(payload.model_dump())
