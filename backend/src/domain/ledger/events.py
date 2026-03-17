from dataclasses import dataclass
from datetime import date, datetime
from decimal import Decimal
from uuid import UUID
from domain.shared.base_event import DomainEvent

@dataclass(frozen=True)
class JournalEntryCreated(DomainEvent):
    entry_date: date
    description: str
    debit_account: str
    credit_account: str
    amount: Decimal
    currency: str
    reference: str | None
    created_by: UUID
    entity_id: UUID

@dataclass(frozen=True)
class JournalEntryPosted(DomainEvent):
    posted_by: UUID
    posted_at: datetime

@dataclass(frozen=True)
class JournalEntryVoided(DomainEvent):
    voided_by: UUID
    void_reason: str

@dataclass(frozen=True)
class AccountCreated(DomainEvent):
    account_code: str
    account_name: str
    account_type: str
    parent_code: str | None
    entity_id: UUID
    created_by: UUID

@dataclass(frozen=True)
class TrialBalancePeriodClosed(DomainEvent):
    fiscal_period_start: date
    fiscal_period_end: date
    closed_by: UUID
