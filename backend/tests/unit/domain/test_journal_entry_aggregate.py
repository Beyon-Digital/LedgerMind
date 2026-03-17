from datetime import date
from decimal import Decimal
from uuid import uuid4
from domain.ledger.aggregates import JournalEntryAggregate


def test_journal_entry_can_be_created_and_posted() -> None:
    aggregate = JournalEntryAggregate()
    user_id = uuid4()
    entity_id = uuid4()

    aggregate.create(
        entry_date=date(2026, 1, 1),
        description="Opening balance",
        debit_account="10000",
        credit_account="30000",
        amount=Decimal("100.00"),
        currency="USD",
        created_by=user_id,
        entity_id=entity_id,
    )

    assert aggregate.status == "DRAFT"
    assert len(aggregate.get_uncommitted_events()) == 1

    aggregate.post(user_id)
    assert aggregate.status == "POSTED"


def test_journal_entry_cannot_be_voided_after_posting() -> None:
    aggregate = JournalEntryAggregate()
    user_id = uuid4()
    entity_id = uuid4()
    aggregate.create(
        entry_date=date(2026, 1, 1),
        description="Opening balance",
        debit_account="10000",
        credit_account="30000",
        amount=Decimal("100.00"),
        currency="USD",
        created_by=user_id,
        entity_id=entity_id,
    )
    aggregate.post(user_id)

    try:
        aggregate.void(user_id, "should fail")
        assert False, "Expected ValueError for voiding non-draft entry"
    except ValueError as exc:
        assert str(exc) == "Only draft entries can be voided"
