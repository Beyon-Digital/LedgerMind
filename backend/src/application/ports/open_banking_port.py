from __future__ import annotations

from abc import ABC, abstractmethod
from datetime import date
from decimal import Decimal
from typing import Any
from uuid import UUID


class OpenBankingPort(ABC):
    """Port for Open Banking API integrations (UK/EU/AU)."""

    @abstractmethod
    async def initiate_consent(self, user_id: UUID, institution_id: str) -> str:
        """Initiate an Open Banking consent flow. Returns consent URL."""
        ...

    @abstractmethod
    async def exchange_authorization(self, code: str, user_id: UUID) -> dict[str, Any]:
        """Exchange an authorization code for account access tokens."""
        ...

    @abstractmethod
    async def list_accounts(self, consent_id: str) -> list[dict[str, Any]]:
        """List all accounts available under a given consent."""
        ...

    @abstractmethod
    async def get_transactions(
        self, account_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Retrieve transactions for an account within a date range."""
        ...

    @abstractmethod
    async def get_balance(self, account_id: str) -> Decimal:
        """Get current balance for an account."""
        ...

    @abstractmethod
    def provider_name(self) -> str:
        """Return the name of the Open Banking provider."""
        ...
