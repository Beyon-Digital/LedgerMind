from __future__ import annotations

from datetime import date
from decimal import Decimal
from typing import Any
from uuid import UUID

from application.ports.open_banking_port import OpenBankingPort


class AUOpenBankingAdapter(OpenBankingPort):
    """Open Banking adapter for Australian banks via the Consumer Data Right (CDR) standard."""

    def __init__(self, client_id: str, client_secret: str, redirect_uri: str) -> None:
        self._client_id = client_id
        self._client_secret = client_secret
        self._redirect_uri = redirect_uri

    async def initiate_consent(self, user_id: UUID, institution_id: str) -> str:
        """Initiate a CDR consent arrangement with an Australian data holder."""
        return f"https://cdr.example.au/authorize?client_id={self._client_id}&data_holder={institution_id}"

    async def exchange_authorization(self, code: str, user_id: UUID) -> dict[str, Any]:
        """Exchange CDR authorization code for access tokens."""
        return {"access_token": "cdr_token_placeholder", "consent_id": "au_consent_placeholder"}

    async def list_accounts(self, consent_id: str) -> list[dict[str, Any]]:
        """List accounts under a CDR consent arrangement."""
        return []

    async def get_transactions(
        self, account_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Retrieve transactions from an Australian bank account via CDR."""
        return []

    async def get_balance(self, account_id: str) -> Decimal:
        """Get the current balance for an Australian bank account."""
        return Decimal("0.00")

    def provider_name(self) -> str:
        """Return the provider name."""
        return "AU Consumer Data Right (CDR)"
