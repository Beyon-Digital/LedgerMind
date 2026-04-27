from __future__ import annotations

from datetime import UTC, date, datetime
from decimal import Decimal

from sqlalchemy import Date, DateTime, ForeignKey, Numeric, String, Text
from sqlalchemy.orm import Mapped, mapped_column, relationship

from infrastructure.database.base import Base


class AccountReadModel(Base):
    __tablename__ = 'read_accounts'

    id: Mapped[str] = mapped_column(String(73), primary_key=True)
    org_id: Mapped[str] = mapped_column(String(36), index=True)
    entity_id: Mapped[str] = mapped_column(String(36), index=True)
    code: Mapped[str] = mapped_column(String(32), index=True)
    name: Mapped[str] = mapped_column(String(255))
    type: Mapped[str] = mapped_column(String(32))
    parent_code: Mapped[str | None] = mapped_column(String(32), nullable=True)
    balance: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    currency: Mapped[str] = mapped_column(String(3), default='USD')


class JournalEntryReadModel(Base):
    __tablename__ = 'read_journal_entries'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(String(36), index=True)
    entity_id: Mapped[str] = mapped_column(String(36), index=True)
    entry_date: Mapped[date] = mapped_column(Date())
    description: Mapped[str] = mapped_column(Text())
    status: Mapped[str] = mapped_column(String(16), index=True)
    total_amount: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    currency: Mapped[str] = mapped_column(String(3), default='USD')
    reference: Mapped[str | None] = mapped_column(String(255), nullable=True)
    created_by: Mapped[str] = mapped_column(String(36))
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))

    lines: Mapped[list['JournalLineReadModel']] = relationship(back_populates='entry', cascade='all, delete-orphan')


class JournalLineReadModel(Base):
    __tablename__ = 'read_journal_lines'

    id: Mapped[str] = mapped_column(String(73), primary_key=True)
    org_id: Mapped[str] = mapped_column(String(36), index=True)
    entity_id: Mapped[str] = mapped_column(String(36), index=True)
    entry_id: Mapped[str] = mapped_column(ForeignKey('read_journal_entries.id'), index=True)
    account_code: Mapped[str] = mapped_column(String(32), index=True)
    account_name: Mapped[str] = mapped_column(String(255))
    description: Mapped[str | None] = mapped_column(Text(), nullable=True)
    debit: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))
    credit: Mapped[Decimal] = mapped_column(Numeric(18, 2), default=Decimal('0'))

    entry: Mapped[JournalEntryReadModel] = relationship(back_populates='lines')
