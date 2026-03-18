from __future__ import annotations

from datetime import date
from decimal import Decimal
from typing import Any
from uuid import UUID

from application.ports.open_banking_port import OpenBankingPort


class UKOpenBankingAdapter(OpenBankingPort):
    """Open Banking adapter for UK banks via the Open Banking Implementation Entity (OBIE) standard."""

    def __init__(self, client_id: str, client_secret: str, redirect_uri: str) -> None:
        self._client_id = client_id
        self._client_secret = client_secret
        self._redirect_uri = redirect_uri
        self._base_url = "https://api.openbanking.org.uk"

    async def initiate_consent(self, user_id: UUID, institution_id: str) -> str:
        """Initiate consent with a UK bank. Returns authorization URL."""
        # In production, this would call the ASPSP's authorization endpoint
        return f"{self._base_url}/authorize?client_id={self._client_id}&institution={institution_id}&redirect_uri={self._redirect_uri}"

    async def exchange_authorization(self, code: str, user_id: UUID) -> dict[str, Any]:
        """Exchange authorization code for access token."""
        # In production: POST to token endpoint with authorization code
        return {"access_token": "ob_token_placeholder", "consent_id": "consent_placeholder"}

    async def list_accounts(self, consent_id: str) -> list[dict[str, Any]]:
        """List accounts under an Open Banking consent."""
        return []

    async def get_transactions(
        self, account_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Retrieve transactions from a UK bank account."""
        return []

    async def get_balance(self, account_id: str) -> Decimal:
        """Get the current balance for a UK bank account."""
        return Decimal("0.00")

    def provider_name(self) -> str:
        """Return the provider name."""
        return "UK Open Banking (OBIE)"
