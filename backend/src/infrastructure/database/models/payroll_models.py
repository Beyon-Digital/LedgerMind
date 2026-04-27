from __future__ import annotations

from datetime import UTC, datetime
from decimal import Decimal

from sqlalchemy import DateTime, Numeric, String
from sqlalchemy.orm import Mapped, mapped_column

from infrastructure.database.base import Base


class PayrollRunModel(Base):
    __tablename__ = 'read_payroll_runs'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(String(36), index=True)
    entity_id: Mapped[str] = mapped_column(String(36), index=True)
    period: Mapped[str] = mapped_column(String(64), index=True)
    employee_count: Mapped[int] = mapped_column(default=0)
    gross_total: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    tax_withheld: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    net_pay: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    currency: Mapped[str] = mapped_column(String(3), default='USD')
    status: Mapped[str] = mapped_column(String(32), index=True, default='PENDING')
    journal_entry_id: Mapped[str | None] = mapped_column(String(36), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC), onupdate=lambda: datetime.now(UTC))
