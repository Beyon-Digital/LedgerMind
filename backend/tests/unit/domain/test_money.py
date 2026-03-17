from decimal import Decimal
from domain.ledger.value_objects import Money


def test_money_addition_same_currency() -> None:
    a = Money(amount=Decimal("10.00"), currency="USD")
    b = Money(amount=Decimal("5.00"), currency="USD")
    assert (a + b).amount == Decimal("15.00")
