from __future__ import annotations

from datetime import date
from typing import Any

from application.ports.erp_integration_port import ERPIntegrationPort


class XeroAdapter(ERPIntegrationPort):
    """Adapter for Xero accounting software integration."""

    def __init__(self, client_id: str, client_secret: str) -> None:
        self._client_id = client_id
        self._client_secret = client_secret
        self._base_url = "https://api.xero.com/api.xro/2.0"

    async def authenticate(self, credentials: dict[str, str]) -> str:
        """Authenticate with Xero via OAuth 2.0."""
        return "xero_session_placeholder"

    async def import_chart_of_accounts(self, session_id: str) -> list[dict[str, Any]]:
        """Import chart of accounts from Xero."""
        return []

    async def import_transactions(
        self, session_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Import bank transactions from Xero."""
        return []

    async def import_invoices(
        self, session_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Import invoices from Xero."""
        return []

    async def import_contacts(self, session_id: str) -> list[dict[str, Any]]:
        """Import contacts from Xero."""
        return []

    async def sync_journal_entry(
        self, session_id: str, entry_data: dict[str, Any]
    ) -> str:
        """Push a journal entry to Xero. Returns Xero journal ID."""
        return "xero_journal_placeholder"

    async def sync_invoice(
        self, session_id: str, invoice_data: dict[str, Any]
    ) -> str:
        """Push an invoice to Xero. Returns Xero invoice ID."""
        return "xero_invoice_placeholder"

    def erp_name(self) -> str:
        """Return the ERP name."""
        return "Xero"
