from dataclasses import dataclass
from datetime import date
from decimal import Decimal
from typing import Any
from uuid import UUID


@dataclass(frozen=True)
class JournalEntryLine:
    account_id: UUID | None
    account_code: str
    debit: Decimal
    credit: Decimal
    memo: str | None = None
    tax_metadata: dict[str, Any] | None = None


@dataclass(frozen=True)
class CreateJournalEntry:
    entry_date: date
    description: str
    lines: list[JournalEntryLine]
    currency: str
    created_by: UUID
    entity_id: UUID
    reference: str | None = None
