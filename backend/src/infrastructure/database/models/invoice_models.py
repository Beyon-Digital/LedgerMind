from __future__ import annotations

from datetime import UTC, date, datetime
from decimal import Decimal

from sqlalchemy import JSON, Date, DateTime, Numeric, String, Text
from sqlalchemy.orm import Mapped, mapped_column

from infrastructure.database.base import Base


class InvoiceModel(Base):
    __tablename__ = 'read_invoices'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(String(36), index=True)
    entity_id: Mapped[str] = mapped_column(String(36), index=True)
    invoice_number: Mapped[str] = mapped_column(String(32), index=True)
    counterparty: Mapped[str] = mapped_column(String(255))
    issue_date: Mapped[date] = mapped_column(Date())
    due_date: Mapped[date] = mapped_column(Date())
    line_items: Mapped[list[dict]] = mapped_column(JSON, default=list)
    subtotal: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    tax_amount: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    total: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    paid_amount: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    currency: Mapped[str] = mapped_column(String(3), default='USD')
    status: Mapped[str] = mapped_column(String(32), index=True, default='DRAFT')
    notes: Mapped[str | None] = mapped_column(Text(), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC), onupdate=lambda: datetime.now(UTC))
