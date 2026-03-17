from dataclasses import dataclass
from datetime import date
from decimal import Decimal
from uuid import UUID

@dataclass(frozen=True)
class CreateJournalEntry:
    entry_date: date
    description: str
    debit_account: str
    credit_account: str
    amount: Decimal
    currency: str
    created_by: UUID
    entity_id: UUID
    reference: str | None = None
