from dataclasses import dataclass
from datetime import date, datetime
from decimal import Decimal
from typing import Any
from uuid import UUID
from domain.shared.base_event import DomainEvent


@dataclass(frozen=True)
class JournalEntryLineData:
    account_id: UUID | None
    account_code: str
    debit: Decimal
    credit: Decimal
    memo: str | None = None
    tax_metadata: dict[str, Any] | None = None


@dataclass(frozen=True)
class JournalEntryCreated(DomainEvent):
    entry_date: date
    description: str
    lines: list[JournalEntryLineData]
    currency: str
    reference: str | None
    created_by: UUID
    entity_id: UUID
    payload_version: int = 2

    # Legacy v1 payload fields retained for backward compatibility with old streams.
    debit_account: str | None = None
    credit_account: str | None = None
    amount: Decimal | None = None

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
