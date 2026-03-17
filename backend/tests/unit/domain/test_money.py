from decimal import Decimal
from datetime import date
from domain.ledger.value_objects import Money
from domain.ledger.value_objects import FiscalPeriod


def test_money_addition_same_currency() -> None:
    a = Money(amount=Decimal("10.00"), currency="USD")
    b = Money(amount=Decimal("5.00"), currency="USD")
    assert (a + b).amount == Decimal("15.00")


def test_fiscal_period_months_count_is_inclusive() -> None:
    period = FiscalPeriod(start=date(2024, 1, 1), end=date(2025, 1, 31))
    assert period.months_count == 13
