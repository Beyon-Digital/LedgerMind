from __future__ import annotations

import pytest
from datetime import date
from decimal import Decimal

from domain.ledger.value_objects import AccountCode, FiscalPeriod, Money


# ---------------------------------------------------------------------------
# Money
# ---------------------------------------------------------------------------

def test_money_addition() -> None:
    a = Money(Decimal("100.00"), "AUD")
    b = Money(Decimal("50.00"), "AUD")
    assert (a + b) == Money(Decimal("150.00"), "AUD")


def test_money_subtraction() -> None:
    a = Money(Decimal("100.00"), "AUD")
    b = Money(Decimal("30.00"), "AUD")
    assert (a - b) == Money(Decimal("70.00"), "AUD")


def test_money_equality() -> None:
    assert Money(Decimal("10.00"), "USD") == Money(Decimal("10.00"), "USD")
    assert Money(Decimal("10.00"), "USD") != Money(Decimal("10.01"), "USD")


def test_money_currency_mismatch_raises() -> None:
    a = Money(Decimal("10.00"), "AUD")
    b = Money(Decimal("10.00"), "USD")
    with pytest.raises(ValueError, match="Currency mismatch"):
        _ = a + b


def test_money_currency_mismatch_subtraction_raises() -> None:
    a = Money(Decimal("10.00"), "AUD")
    b = Money(Decimal("5.00"), "GBP")
    with pytest.raises(ValueError, match="Currency mismatch"):
        _ = a - b


# ---------------------------------------------------------------------------
# AccountCode
# ---------------------------------------------------------------------------

def test_account_code_is_asset() -> None:
    assert AccountCode("1000").is_asset is True
    assert AccountCode("1999").is_asset is True


def test_account_code_is_liability() -> None:
    assert AccountCode("2000").is_liability is True
    assert AccountCode("2100").is_liability is True


def test_account_code_is_equity() -> None:
    assert AccountCode("3000").is_equity is True


def test_account_code_is_revenue() -> None:
    assert AccountCode("4000").is_revenue is True


def test_account_code_is_expense() -> None:
    assert AccountCode("5000").is_expense is True


def test_account_code_type_exclusivity() -> None:
    code = AccountCode("1000")
    assert code.is_asset is True
    assert code.is_liability is False
    assert code.is_equity is False
    assert code.is_revenue is False
    assert code.is_expense is False


# ---------------------------------------------------------------------------
# FiscalPeriod
# ---------------------------------------------------------------------------

def test_fiscal_period_start_must_be_before_end() -> None:
    with pytest.raises(ValueError, match="start must be before end"):
        FiscalPeriod(start=date(2024, 12, 31), end=date(2024, 1, 1))


def test_fiscal_period_equal_dates_raises() -> None:
    with pytest.raises(ValueError, match="start must be before end"):
        FiscalPeriod(start=date(2024, 6, 30), end=date(2024, 6, 30))


def test_fiscal_period_contains_date() -> None:
    period = FiscalPeriod(start=date(2024, 7, 1), end=date(2025, 6, 30))
    assert period.contains(date(2024, 7, 1)) is True
    assert period.contains(date(2025, 1, 15)) is True
    assert period.contains(date(2025, 6, 30)) is True
    assert period.contains(date(2025, 7, 1)) is False


def test_fiscal_period_month_count() -> None:
    period = FiscalPeriod(start=date(2024, 7, 1), end=date(2025, 6, 30))
    assert period.months_count == 12


def test_fiscal_period_single_month_count() -> None:
    period = FiscalPeriod(start=date(2024, 10, 1), end=date(2024, 10, 31))
    assert period.months_count == 1


def test_fiscal_period_thirteen_months() -> None:
    period = FiscalPeriod(start=date(2024, 1, 1), end=date(2025, 1, 31))
    assert period.months_count == 13
