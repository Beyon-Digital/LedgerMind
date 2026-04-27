from dataclasses import dataclass
from datetime import date, datetime, timezone
from decimal import Decimal
from uuid import UUID
from domain.shared.base_aggregate import AggregateRoot
from domain.ledger.events import AccountCreated, JournalEntryCreated, JournalEntryLineData, JournalEntryPosted, JournalEntryVoided

@dataclass
class JournalLine:
    account_id: UUID | None
    account_code: str
    debit: Decimal
    credit: Decimal
    memo: str | None = None
    tax_metadata: dict | None = None

class JournalEntryAggregate(AggregateRoot):
    def __init__(self, aggregate_id: UUID | None = None):
        super().__init__(aggregate_id)
        self.status = "NEW"
        self.entry_date: date | None = None
        self.description = ""
        self.lines: list[JournalLine] = []
        self.entity_id: UUID | None = None

    def create(
        self,
        entry_date: date,
        description: str,
        lines: list[JournalLine],
        currency: str,
        created_by: UUID,
        entity_id: UUID,
        reference: str | None = None,
    ) -> None:
        if self.status != "NEW":
            raise ValueError("Already created")
        self._validate_lines(lines)
        self._record(JournalEntryCreated(
            aggregate_id=self.aggregate_id,
            aggregate_type="JournalEntry",
            event_type="JournalEntryCreated",
            entry_date=entry_date,
            description=description,
            lines=[
                JournalEntryLineData(
                    account_id=line.account_id,
                    account_code=line.account_code,
                    debit=line.debit,
                    credit=line.credit,
                    memo=line.memo,
                    tax_metadata=line.tax_metadata,
                )
                for line in lines
            ],
            currency=currency,
            reference=reference,
            created_by=created_by,
            entity_id=entity_id,
            event_version=2,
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
        if self.status != "DRAFT":
            raise ValueError("Only draft entries can be voided")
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
        if event.payload_version >= 2 and event.lines:
            self.lines = [
                JournalLine(
                    account_id=line.account_id,
                    account_code=line.account_code,
                    debit=line.debit,
                    credit=line.credit,
                    memo=line.memo,
                    tax_metadata=line.tax_metadata,
                )
                for line in event.lines
            ]
        else:
            if not (event.debit_account and event.credit_account and event.amount is not None):
                raise ValueError("Invalid JournalEntryCreated payload: missing legacy fields")
            self.lines = [
                JournalLine(account_id=None, account_code=event.debit_account, debit=event.amount, credit=Decimal('0')),
                JournalLine(account_id=None, account_code=event.credit_account, debit=Decimal('0'), credit=event.amount),
            ]
        self._validate_lines(self.lines)
        self.entity_id = event.entity_id

    @staticmethod
    def _validate_lines(lines: list[JournalLine]) -> None:
        if len(lines) < 2:
            raise ValueError("Journal entries must have at least two lines")
        total_debit = sum((line.debit for line in lines), Decimal('0'))
        total_credit = sum((line.credit for line in lines), Decimal('0'))
        if total_debit != total_credit:
            raise ValueError("Journal entry debits and credits must balance")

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
