from decimal import Decimal

from domain.invoicing.aggregates import InvoiceAggregate
from domain.inventory.aggregates import InventoryItemAggregate
from domain.payroll.aggregates import PayrollRunAggregate
from domain.reconciliation.aggregates import ReconciliationAggregate


def test_invoice_status_flow() -> None:
    invoice = InvoiceAggregate()
    invoice.send()
    invoice.record_payment(fully_paid=False)
    assert invoice.status == "PARTIALLY_PAID"
    invoice.record_payment(fully_paid=True)
    assert invoice.status == "PAID"


def test_invoice_overdue_and_write_off_flow() -> None:
    invoice = InvoiceAggregate()
    invoice.send()
    invoice.mark_overdue()
    assert invoice.status == "OVERDUE"
    invoice.write_off()
    assert invoice.status == "WRITTEN_OFF"


def test_invoice_invalid_transition_raises() -> None:
    invoice = InvoiceAggregate()
    try:
        invoice.record_payment(fully_paid=True)
        assert False, "Expected ValueError when paying a draft invoice"
    except ValueError as exc:
        assert str(exc) == "Payments can only be recorded for sent invoices"


def test_payroll_status_flow() -> None:
    payroll = PayrollRunAggregate()
    payroll.process()
    payroll.approve()
    payroll.pay()
    assert payroll.status == "PAID"


def test_payroll_invalid_transition_raises() -> None:
    payroll = PayrollRunAggregate()
    try:
        payroll.approve()
        assert False, "Expected ValueError when approving pending payroll"
    except ValueError as exc:
        assert str(exc) == "Only processed payroll runs can be approved"


def test_inventory_fifo_issue_cost() -> None:
    item = InventoryItemAggregate()
    item.receive(5, Decimal("2.00"))
    item.receive(3, Decimal("3.00"))
    total_cost = item.issue(6)
    assert total_cost == Decimal("13.00")
    assert item.quantity == 2


def test_inventory_invalid_operations_raise() -> None:
    item = InventoryItemAggregate()
    try:
        item.receive(1, Decimal("-1.00"))
        assert False, "Expected ValueError for negative cost"
    except ValueError as exc:
        assert str(exc) == "Unit cost cannot be negative"

    item.receive(1, Decimal("1.00"))
    try:
        item.issue(2)
        assert False, "Expected ValueError for insufficient quantity"
    except ValueError as exc:
        assert str(exc) == "Insufficient inventory"


def test_reconciliation_tracks_matching() -> None:
    rec = ReconciliationAggregate()
    rec.add_unmatched("tx-1")
    rec.add_unmatched("tx-2")
    rec.match("tx-1")
    assert rec.status == "IN_PROGRESS"
    rec.match("tx-2")
    assert rec.status == "RECONCILED"


def test_reconciliation_match_requires_unmatched_transaction() -> None:
    rec = ReconciliationAggregate()
    try:
        rec.match("tx-404")
        assert False, "Expected ValueError for unknown transaction"
    except ValueError as exc:
        assert str(exc) == "Transaction tx-404 is not in the unmatched list"
