from __future__ import annotations

from datetime import date
from typing import Any

from application.ports.erp_integration_port import ERPIntegrationPort


class QuickBooksAdapter(ERPIntegrationPort):
    """Adapter for QuickBooks Online integration."""

    def __init__(self, client_id: str, client_secret: str, realm_id: str) -> None:
        self._client_id = client_id
        self._client_secret = client_secret
        self._realm_id = realm_id
        self._base_url = "https://quickbooks.api.intuit.com/v3"

    async def authenticate(self, credentials: dict[str, str]) -> str:
        """Authenticate with QuickBooks via OAuth 2.0."""
        return "qb_session_placeholder"

    async def import_chart_of_accounts(self, session_id: str) -> list[dict[str, Any]]:
        """Import chart of accounts from QuickBooks."""
        return []

    async def import_transactions(
        self, session_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Import transactions from QuickBooks."""
        return []

    async def import_invoices(
        self, session_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Import invoices from QuickBooks."""
        return []

    async def import_contacts(self, session_id: str) -> list[dict[str, Any]]:
        """Import customers and vendors from QuickBooks."""
        return []

    async def sync_journal_entry(
        self, session_id: str, entry_data: dict[str, Any]
    ) -> str:
        """Push a journal entry to QuickBooks. Returns QuickBooks journal ID."""
        return "qb_journal_placeholder"

    async def sync_invoice(
        self, session_id: str, invoice_data: dict[str, Any]
    ) -> str:
        """Push an invoice to QuickBooks. Returns QuickBooks invoice ID."""
        return "qb_invoice_placeholder"

    def erp_name(self) -> str:
        """Return the ERP name."""
        return "QuickBooks Online"
