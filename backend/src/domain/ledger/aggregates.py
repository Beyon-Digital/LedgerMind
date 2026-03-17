from dataclasses import dataclass
from datetime import date, datetime, timezone
from decimal import Decimal
from uuid import UUID
from domain.shared.base_aggregate import AggregateRoot
from domain.ledger.events import JournalEntryCreated, JournalEntryPosted, JournalEntryVoided, AccountCreated

@dataclass
class JournalLine:
    debit_account: str
    credit_account: str
    amount: Decimal

class JournalEntryAggregate(AggregateRoot):
    def __init__(self, aggregate_id: UUID | None = None):
        super().__init__(aggregate_id)
        self.status = "NEW"
        self.entry_date: date | None = None
        self.description = ""
        self.lines: list[JournalLine] = []
        self.entity_id: UUID | None = None

    def create(self, entry_date: date, description: str, debit_account: str, credit_account: str, amount: Decimal, currency: str, created_by: UUID, entity_id: UUID, reference: str | None = None) -> None:
        if self.status != "NEW":
            raise ValueError("Already created")
        self._record(JournalEntryCreated(
            aggregate_id=self.aggregate_id,
            aggregate_type="JournalEntry",
            event_type="JournalEntryCreated",
            entry_date=entry_date,
            description=description,
            debit_account=debit_account,
            credit_account=credit_account,
            amount=amount,
            currency=currency,
            reference=reference,
            created_by=created_by,
            entity_id=entity_id,
        ))

    def post(self, posted_by: UUID) -> None:
        if self.status != "DRAFT":
            raise ValueError("Only draft entries can be posted")
        self._record(JournalEntryPosted(
            aggregate_id=self.aggregate_id,
            aggregate_type="JournalEntry",
            event_type="JournalEntryPosted",
            posted_by=posted_by,
            posted_at=datetime.now(timezone.utc),
        ))

    def void(self, voided_by: UUID, reason: str) -> None:
        if self.status == "POSTED":
            raise ValueError("Posted entries cannot be voided")
        self._record(JournalEntryVoided(
            aggregate_id=self.aggregate_id,
            aggregate_type="JournalEntry",
            event_type="JournalEntryVoided",
            voided_by=voided_by,
            void_reason=reason,
        ))

    def _on_journalentrycreated(self, event: JournalEntryCreated) -> None:
        self.status = "DRAFT"
        self.entry_date = event.entry_date
        self.description = event.description
        self.lines = [JournalLine(event.debit_account, event.credit_account, event.amount)]
        self.entity_id = event.entity_id

    def _on_journalentryposted(self, event: JournalEntryPosted) -> None:
        self.status = "POSTED"

    def _on_journalentryvoided(self, event: JournalEntryVoided) -> None:
        self.status = "VOIDED"

class ChartOfAccountsAggregate(AggregateRoot):
    def __init__(self, aggregate_id: UUID | None = None):
        super().__init__(aggregate_id)
        self.accounts: dict[str, dict[str, str | None]] = {}

    def add_account(self, code: str, name: str, account_type: str, parent_code: str | None, entity_id: UUID, created_by: UUID) -> None:
        if code in self.accounts:
            raise ValueError("Account exists")
        self._record(AccountCreated(
            aggregate_id=self.aggregate_id,
            aggregate_type="ChartOfAccounts",
            event_type="AccountCreated",
            account_code=code,
            account_name=name,
            account_type=account_type,
            parent_code=parent_code,
            entity_id=entity_id,
            created_by=created_by,
        ))

    def _on_accountcreated(self, event: AccountCreated) -> None:
        self.accounts[event.account_code] = {"name": event.account_name, "type": event.account_type, "parent": event.parent_code}
