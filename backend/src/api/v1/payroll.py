from fastapi import APIRouter
from pydantic import BaseModel

from application.commands.payroll_commands import ProcessPayrollHandler

router = APIRouter(prefix="/payroll", tags=["payroll"])


class PayrollCommand(BaseModel):
    approve: bool = True
    pay: bool = False


@router.get("/health")
async def health() -> dict[str, str]:
    return {"module": "payroll", "status": "ok"}


@router.post("/runs")
async def process_payroll(payload: PayrollCommand) -> dict:
    handler = ProcessPayrollHandler()
    return await handler.handle(payload.model_dump())
