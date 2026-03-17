from fastapi import APIRouter
from pydantic import BaseModel

from application.commands.invoice_commands import CreateInvoiceHandler

router = APIRouter(prefix="/invoices", tags=["invoices"])


class InvoiceCommand(BaseModel):
    send: bool = True
    record_payment: bool = False
    fully_paid: bool = False
    mark_overdue: bool = False
    write_off: bool = False


@router.get("/health")
async def health() -> dict[str, str]:
    return {"module": "invoices", "status": "ok"}


@router.post("")
async def create_invoice(payload: InvoiceCommand) -> dict:
    handler = CreateInvoiceHandler()
    return await handler.handle(payload.model_dump())
