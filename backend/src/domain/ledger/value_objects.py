from dataclasses import dataclass
from datetime import date
from decimal import Decimal
from uuid import UUID
import re

ISO_4217 = {"USD", "EUR", "GBP", "INR", "AUD"}

@dataclass(frozen=True)
class Money:
    amount: Decimal
    currency: str

    def __post_init__(self) -> None:
        if self.currency not in ISO_4217:
            raise ValueError("Unsupported currency")

    def __add__(self, other: "Money") -> "Money":
        if self.currency != other.currency:
            raise ValueError("Currency mismatch")
        return Money(self.amount + other.amount, self.currency)

    def __sub__(self, other: "Money") -> "Money":
        if self.currency != other.currency:
            raise ValueError("Currency mismatch")
        return Money(self.amount - other.amount, self.currency)

    def __neg__(self) -> "Money":
        return Money(-self.amount, self.currency)

@dataclass(frozen=True)
class AccountCode:
    code: str

    def __post_init__(self) -> None:
        if not re.fullmatch(r"\d{4,5}(\.\d+)?", self.code):
            raise ValueError("Invalid account code")

    def _lead(self) -> str:
        return self.code[0]

    @property
    def is_asset(self) -> bool:
        return self._lead() == "1"
    @property
    def is_liability(self) -> bool:
        return self._lead() == "2"
    @property
    def is_equity(self) -> bool:
        return self._lead() == "3"
    @property
    def is_revenue(self) -> bool:
        return self._lead() == "4"
    @property
    def is_expense(self) -> bool:
        return self._lead() == "5"

@dataclass(frozen=True)
class FiscalPeriod:
    start: date
    end: date

    def __post_init__(self) -> None:
        if self.start >= self.end:
            raise ValueError("start must be before end")

    def contains(self, d: date) -> bool:
        return self.start <= d <= self.end

    @property
    def months_count(self) -> int:
        return (self.end.year - self.start.year) * 12 + (self.end.month - self.start.month) + 1

@dataclass(frozen=True)
class TaxRate:
    rate: Decimal
    name: str
    jurisdiction: str

    def __post_init__(self) -> None:
        if self.rate < 0 or self.rate > 1:
            raise ValueError("rate must be between 0 and 1")

@dataclass(frozen=True)
class EntityId:
    value: UUID
