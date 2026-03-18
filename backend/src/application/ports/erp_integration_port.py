from __future__ import annotations

from abc import ABC, abstractmethod
from datetime import date
from typing import Any
from uuid import UUID


class ERPIntegrationPort(ABC):
    """Port for ERP system integrations (Xero, QuickBooks, etc.)."""

    @abstractmethod
    async def authenticate(self, credentials: dict[str, str]) -> str:
        """Authenticate with the ERP system. Returns a session/token identifier."""
        ...

    @abstractmethod
    async def import_chart_of_accounts(self, session_id: str) -> list[dict[str, Any]]:
        """Import the chart of accounts from the ERP system."""
        ...

    @abstractmethod
    async def import_transactions(
        self, session_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Import transactions from the ERP system within a date range."""
        ...

    @abstractmethod
    async def import_invoices(
        self, session_id: str, from_date: date, to_date: date
    ) -> list[dict[str, Any]]:
        """Import invoices from the ERP system."""
        ...

    @abstractmethod
    async def import_contacts(self, session_id: str) -> list[dict[str, Any]]:
        """Import contacts/counterparties from the ERP system."""
        ...

    @abstractmethod
    async def sync_journal_entry(
        self, session_id: str, entry_data: dict[str, Any]
    ) -> str:
        """Push a journal entry to the ERP system. Returns the external ID."""
        ...

    @abstractmethod
    async def sync_invoice(
        self, session_id: str, invoice_data: dict[str, Any]
    ) -> str:
        """Push an invoice to the ERP system. Returns the external ID."""
        ...

    @abstractmethod
    def erp_name(self) -> str:
        """Return the name of the ERP system."""
        ...
