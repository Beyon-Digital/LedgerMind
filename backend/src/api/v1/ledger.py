from datetime import date
from decimal import Decimal
from uuid import UUID

from fastapi import APIRouter, Depends
from pydantic import BaseModel

from api.dependencies import get_current_user, get_event_store
from application.commands.ledger_commands import CreateJournalEntryHandler
from application.queries.ledger_queries import GetLedgerBalanceQueryHandler
from domain.ledger.commands import CreateJournalEntry
from domain.ledger.events import JournalEntryCreated

router = APIRouter(prefix="/ledger", tags=["ledger"])


class JournalEntryRequest(BaseModel):
    entry_date: date
    description: str
    debit_account: str
    credit_account: str
    amount: Decimal
    currency: str = "USD"
    entity_id: UUID
    reference: str | None = None


@router.get("/health")
async def health() -> dict[str, str]:
    return {"module": "ledger", "status": "ok"}


@router.post("/entries")
async def create_entry(
    payload: JournalEntryRequest,
    current_user: dict[str, str] = Depends(get_current_user),
    event_store=Depends(get_event_store),
) -> dict[str, str]:
    handler = CreateJournalEntryHandler(event_store=event_store)
    command = CreateJournalEntry(
        entry_date=payload.entry_date,
        description=payload.description,
        debit_account=payload.debit_account,
        credit_account=payload.credit_account,
        amount=payload.amount,
        currency=payload.currency,
        created_by=UUID(current_user["id"]),
        entity_id=payload.entity_id,
        reference=payload.reference,
    )
    aggregate_id = await handler.handle(command)
    return {"aggregate_id": aggregate_id}


@router.get("/entries")
async def list_entries(event_store=Depends(get_event_store)) -> dict[str, list[dict]]:
    events = await event_store.list_events("JournalEntryCreated")
    entries = [
        {
            "aggregate_id": str(event.aggregate_id),
            "entry_date": event.entry_date.isoformat(),
            "description": event.description,
            "debit_account": event.debit_account,
            "credit_account": event.credit_account,
            "amount": str(event.amount),
            "currency": event.currency,
        }
        for event in events
        if isinstance(event, JournalEntryCreated)
    ]
    return {"entries": entries}


@router.get("/balance")
async def get_balance(currency: str = "USD", event_store=Depends(get_event_store)) -> dict[str, str]:
    handler = GetLedgerBalanceQueryHandler(event_store=event_store)
    return await handler.handle({"currency": currency})
