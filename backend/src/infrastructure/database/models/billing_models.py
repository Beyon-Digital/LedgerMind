from __future__ import annotations

from datetime import UTC, datetime

from sqlalchemy import Boolean, DateTime, ForeignKey, Integer, String, Text
from sqlalchemy.orm import Mapped, mapped_column

from infrastructure.database.base import Base


class SubscriptionPlanModel(Base):
    __tablename__ = 'subscription_plans'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    name: Mapped[str] = mapped_column(String(128))
    display_order: Mapped[int] = mapped_column(Integer(), default=0)
    billing_interval: Mapped[str] = mapped_column(String(32))  # monthly, annual, one_time
    amount: Mapped[int] = mapped_column(Integer())  # in smallest currency unit (paisa/cents)
    currency: Mapped[str] = mapped_column(String(3), default='INR')
    razorpay_plan_id: Mapped[str | None] = mapped_column(String(128), nullable=True)
    feature_tier: Mapped[str] = mapped_column(String(64), default='starter')
    is_active: Mapped[bool] = mapped_column(Boolean, default=True)
    metadata_json: Mapped[str | None] = mapped_column(Text(), nullable=True)  # JSON
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))


class OrgSubscriptionModel(Base):
    __tablename__ = 'org_subscriptions'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(ForeignKey('organisations.id'), index=True)
    plan_id: Mapped[str] = mapped_column(ForeignKey('subscription_plans.id'), index=True)
    status: Mapped[str] = mapped_column(String(32))  # active, cancelled, past_due, trialing
    razorpay_subscription_id: Mapped[str | None] = mapped_column(String(128), nullable=True, unique=True)
    current_period_start: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    current_period_end: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    trial_ends_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    cancelled_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    cancel_at_period_end: Mapped[bool] = mapped_column(Boolean, default=False)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))


class PaymentOrderModel(Base):
    __tablename__ = 'payment_orders'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(ForeignKey('organisations.id'), index=True)
    razorpay_order_id: Mapped[str | None] = mapped_column(String(128), nullable=True)
    payment_link_id: Mapped[str | None] = mapped_column(String(128), nullable=True)
    type: Mapped[str] = mapped_column(String(32))  # subscription, one_time
    amount: Mapped[int] = mapped_column(Integer())
    currency: Mapped[str] = mapped_column(String(3), default='INR')
    status: Mapped[str] = mapped_column(String(32), default='pending')
    idempotency_key: Mapped[str] = mapped_column(String(128), unique=True, index=True)
    metadata_json: Mapped[str | None] = mapped_column(Text(), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))


class PaymentEventModel(Base):
    __tablename__ = 'payment_events'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str | None] = mapped_column(String(36), nullable=True, index=True)
    razorpay_event_id: Mapped[str] = mapped_column(String(128), unique=True, index=True)
    event_type: Mapped[str] = mapped_column(String(128))
    payload: Mapped[str] = mapped_column(Text())  # JSON
    processed_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    is_duplicate: Mapped[bool] = mapped_column(Boolean, default=False)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))


class BillingInvoiceModel(Base):
    __tablename__ = 'billing_invoices'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(ForeignKey('organisations.id'), index=True)
    subscription_id: Mapped[str | None] = mapped_column(ForeignKey('org_subscriptions.id'), nullable=True)
    razorpay_invoice_id: Mapped[str | None] = mapped_column(String(128), nullable=True)
    amount: Mapped[int] = mapped_column(Integer())
    currency: Mapped[str] = mapped_column(String(3), default='INR')
    status: Mapped[str] = mapped_column(String(32), default='pending')
    pdf_url: Mapped[str | None] = mapped_column(String(512), nullable=True)
    period_start: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    period_end: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))
