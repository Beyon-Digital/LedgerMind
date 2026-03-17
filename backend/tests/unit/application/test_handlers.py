import asyncio
from datetime import date
from decimal import Decimal
from uuid import uuid4

from application.commands.copilot_commands import RunCopilotCommandHandler
from application.commands.invoice_commands import CreateInvoiceHandler
from application.commands.ledger_commands import CreateJournalEntryHandler
from application.commands.payroll_commands import ProcessPayrollHandler
from application.commands.reconciliation_commands import ReconcileTransactionsHandler
from application.queries.audit_queries import GetAuditTrailQueryHandler
from application.queries.ledger_queries import GetLedgerBalanceQueryHandler
from domain.ledger.commands import CreateJournalEntry
from infrastructure.event_store.postgres_event_store import InMemoryEventStore


def test_workflow_handlers_return_expected_shapes() -> None:
    invoice_result = asyncio.run(CreateInvoiceHandler().handle({"send": True}))
    payroll_result = asyncio.run(ProcessPayrollHandler().handle({"approve": True, "pay": True}))
    reconciliation_result = asyncio.run(
        ReconcileTransactionsHandler().handle(
            {
                "unmatched_transaction_ids": ["tx-1"],
                "matched_transaction_ids": ["tx-1"],
            }
        )
    )
    copilot_result = asyncio.run(RunCopilotCommandHandler().handle({"prompt": "show overdue invoices"}))

    assert invoice_result["status"] == "SENT"
    assert payroll_result["status"] == "PAID"
    assert reconciliation_result["status"] == "RECONCILED"
    assert "suggestion" in copilot_result


def test_ledger_queries_derive_balance_and_audit_log_from_events() -> None:
    event_store = InMemoryEventStore()
    command = CreateJournalEntry(
        entry_date=date(2026, 1, 1),
        description="Opening balance",
        debit_account="10000",
        credit_account="30000",
        amount=Decimal("125.00"),
        currency="USD",
        created_by=uuid4(),
        entity_id=uuid4(),
    )

    asyncio.run(CreateJournalEntryHandler(event_store=event_store).handle(command))
    balance = asyncio.run(GetLedgerBalanceQueryHandler(event_store=event_store).handle({"currency": "USD"}))
    audit_log = asyncio.run(GetAuditTrailQueryHandler(event_store=event_store).handle({"limit": 10}))

    assert balance == {"balance": "125.00", "currency": "USD"}
    assert len(audit_log["events"]) == 1


def test_reconciliation_handler_rejects_invalid_match_payload() -> None:
    try:
        asyncio.run(
            ReconcileTransactionsHandler().handle(
                {"unmatched_transaction_ids": ["tx-1"], "matched_transaction_ids": ["tx-2"]}
            )
        )
        assert False, "Expected ValueError when matched transactions are not declared as unmatched first"
    except ValueError as exc:
        assert str(exc) == "Matched transaction IDs must be present in unmatched transaction IDs"
