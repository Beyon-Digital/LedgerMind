from __future__ import annotations

from datetime import UTC, datetime

from sqlalchemy import Boolean, DateTime, ForeignKey, String, Text
from sqlalchemy.orm import Mapped, mapped_column, relationship

from infrastructure.database.base import Base


class OrganisationModel(Base):
    __tablename__ = 'organisations'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    name: Mapped[str] = mapped_column(String(255))
    country_code: Mapped[str] = mapped_column(String(16), default='US')
    tax_adapter: Mapped[str] = mapped_column(String(64), default='australia_ato')
    subscription_tier: Mapped[str] = mapped_column(String(64), default='starter')
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))

    # Extended fields
    legal_type: Mapped[str | None] = mapped_column(String(64), nullable=True)
    industry: Mapped[str | None] = mapped_column(String(64), nullable=True)
    timezone: Mapped[str | None] = mapped_column(String(64), nullable=True, default='UTC')
    address_line1: Mapped[str | None] = mapped_column(String(255), nullable=True)
    address_line2: Mapped[str | None] = mapped_column(String(255), nullable=True)
    address_city: Mapped[str | None] = mapped_column(String(128), nullable=True)
    address_state: Mapped[str | None] = mapped_column(String(128), nullable=True)
    address_postcode: Mapped[str | None] = mapped_column(String(32), nullable=True)
    tax_ids: Mapped[str | None] = mapped_column(Text(), nullable=True)  # JSON string
    logo_url: Mapped[str | None] = mapped_column(String(512), nullable=True)
    is_active: Mapped[bool] = mapped_column(Boolean, default=True)

    entities: Mapped[list['LegalEntityModel']] = relationship(back_populates='organisation', cascade='all, delete-orphan')
    users: Mapped[list['UserModel']] = relationship(back_populates='organisation', cascade='all, delete-orphan')


class LegalEntityModel(Base):
    __tablename__ = 'legal_entities'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(ForeignKey('organisations.id'), index=True)
    name: Mapped[str] = mapped_column(String(255))
    jurisdiction: Mapped[str] = mapped_column(String(32), default='US')
    base_currency: Mapped[str] = mapped_column(String(3), default='USD')
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))

    # Extended fields
    legal_form: Mapped[str | None] = mapped_column(String(64), nullable=True)
    industry: Mapped[str | None] = mapped_column(String(64), nullable=True)
    address_line1: Mapped[str | None] = mapped_column(String(255), nullable=True)
    address_city: Mapped[str | None] = mapped_column(String(128), nullable=True)
    address_country: Mapped[str | None] = mapped_column(String(16), nullable=True)
    tax_registration_number: Mapped[str | None] = mapped_column(String(128), nullable=True)
    fiscal_year_start: Mapped[str | None] = mapped_column(String(10), nullable=True)  # MM-DD format
    financial_year_end: Mapped[str | None] = mapped_column(String(10), nullable=True)  # MM-DD format
    is_active: Mapped[bool] = mapped_column(Boolean, default=True)

    organisation: Mapped[OrganisationModel] = relationship(back_populates='entities')


class UserModel(Base):
    __tablename__ = 'users'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(ForeignKey('organisations.id'), index=True)
    email: Mapped[str] = mapped_column(String(255), unique=True, index=True)
    full_name: Mapped[str] = mapped_column(String(255))
    password_hash: Mapped[str] = mapped_column(Text())
    roles: Mapped[str] = mapped_column(Text(), default='org:admin,entity:controller,team:accountant,audit:reader')
    preferred_mode: Mapped[str] = mapped_column(String(16), default='simple')
    is_active: Mapped[bool] = mapped_column(Boolean, default=True)
    last_login: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))

    # Extended fields
    phone: Mapped[str | None] = mapped_column(String(32), nullable=True, unique=True, index=True)

    organisation: Mapped[OrganisationModel] = relationship(back_populates='users')
