from __future__ import annotations

from datetime import date
from decimal import Decimal
from typing import Any
from uuid import UUID

from application.ports.open_banking_port import OpenBankingPort


class EUOpenBankingAdapter(OpenBankingPort):
    """Open Banking adapter for EU banks via PSD2 / Berlin Group NextGenPSD2 standard."""

    def __init__(self, client_id: str, client_certificate: str, redirect_uri: str) -> None:
        self._client_id = client_id
        self._client_certificate = client_certificate
        self._redirect_uri = redirect_uri

    async def initiate_consent(self, user_id: UUID, institution_id: str) -> str:
        """Initiate a PSD2 consent request with an EU ASPSP."""
        return f"https://psd2.example.eu/authorize?client_id={self._client_id}&institution={institution_id}"

    async def exchange_authorization(self, code: str, user_id: UUID) -> dict[str, Any]:
        """Exchange PSD2 authorization code for access credentials."""
        return {"access_token": "psd2_token_placeholder", "consent_id": "eu_consent_placeholder"}

    async def list_accounts(self, consent_id: str) -> list[dict[str, Any]]:
        """List accounts under a PSD2 consent."""
        return []

    async def get_transactions(
        self, account_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Retrieve transactions from an EU bank account via PSD2."""
        return []

    async def get_balance(self, account_id: str) -> Decimal:
        """Get the current balance for an EU bank account."""
        return Decimal("0.00")

    def provider_name(self) -> str:
        """Return the provider name."""
        return "EU PSD2 (NextGenPSD2)"
