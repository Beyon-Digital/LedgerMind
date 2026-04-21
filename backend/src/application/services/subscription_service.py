from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta
from uuid import uuid4

from sqlalchemy import select

from application.ports.payment_gateway_port import PaymentGatewayPort
from infrastructure.database.models.auth_models import OrganisationModel
from infrastructure.database.models.billing_models import (
    BillingInvoiceModel,
    OrgSubscriptionModel,
    PaymentEventModel,
    PaymentOrderModel,
    SubscriptionPlanModel,
)


class SubscriptionService:
    def __init__(self, db, gateway: PaymentGatewayPort) -> None:
        self._db = db
        self._gw = gateway

    async def list_plans(self) -> list[dict]:
        async with self._db.session() as session:
            result = await session.execute(
                select(SubscriptionPlanModel)
                .where(SubscriptionPlanModel.is_active == True)
                .order_by(SubscriptionPlanModel.display_order)
            )
            plans = result.scalars().all()
            return [self._plan_dict(p) for p in plans]

    async def get_subscription(self, org_id: str) -> dict | None:
        async with self._db.session() as session:
            result = await session.execute(
                select(OrgSubscriptionModel)
                .where(OrgSubscriptionModel.org_id == org_id)
                .order_by(OrgSubscriptionModel.created_at.desc())
            )
            sub = result.scalar_one_or_none()
            if not sub:
                return None
            plan = await session.get(SubscriptionPlanModel, sub.plan_id)
            return self._subscription_dict(sub, plan)

    async def initiate_checkout(self, org_id: str, plan_id: str, billing_interval: str) -> dict:
        async with self._db.session() as session:
            plan = await session.get(SubscriptionPlanModel, plan_id)
            if not plan:
                raise ValueError("Plan not found")
            org = await session.get(OrganisationModel, org_id)
            if not org:
                raise ValueError("Organisation not found")

        idem_key = f"checkout-{org_id}-{plan_id}-{billing_interval}-{int(datetime.now(UTC).timestamp())}"

        if plan.billing_interval == "one_time":
            result = await self._gw.create_payment_link(
                amount=plan.amount,
                currency=plan.currency,
                description=f"LedgerMind {plan.name}",
                reference_id=idem_key,
                callback_url=None,
                notify=None,
            )
            checkout_url = result.get("short_url", "")
            payment_link_id = result.get("id")
            order_type = "one_time"
            razorpay_order_id = None
        else:
            result = await self._gw.create_subscription(
                plan_id=plan.razorpay_plan_id or plan_id,
                total_count=12 if billing_interval == "monthly" else 1,
                quantity=1,
                notify_info=None,
            )
            checkout_url = result.get("short_url", "")
            razorpay_order_id = result.get("id")
            payment_link_id = None
            order_type = "subscription"

        async with self._db.session() as session:
            order = PaymentOrderModel(
                id=str(uuid4()),
                org_id=org_id,
                razorpay_order_id=razorpay_order_id,
                payment_link_id=payment_link_id,
                type=order_type,
                amount=plan.amount,
                currency=plan.currency,
                status="pending",
                idempotency_key=idem_key,
                metadata_json=json.dumps({"plan_id": plan_id, "billing_interval": billing_interval}),
            )
            session.add(order)
            await session.commit()

        return {"checkout_url": checkout_url, "order_id": order.id}

    async def activate_subscription(self, org_id: str, plan_id: str, razorpay_subscription_id: str, event_payload: dict) -> None:
        async with self._db.session() as session:
            sub = OrgSubscriptionModel(
                id=str(uuid4()),
                org_id=org_id,
                plan_id=plan_id,
                status="active",
                razorpay_subscription_id=razorpay_subscription_id,
                current_period_start=datetime.now(UTC),
                current_period_end=datetime.now(UTC) + timedelta(days=30),
            )
            session.add(sub)
            org = await session.get(OrganisationModel, org_id)
            if org:
                plan = await session.get(SubscriptionPlanModel, plan_id)
                if plan:
                    org.subscription_tier = plan.feature_tier
            await session.commit()

    async def cancel_subscription(self, org_id: str, at_period_end: bool = True) -> dict:
        async with self._db.session() as session:
            result = await session.execute(
                select(OrgSubscriptionModel).where(
                    OrgSubscriptionModel.org_id == org_id,
                    OrgSubscriptionModel.status == "active",
                ).order_by(OrgSubscriptionModel.created_at.desc())
            )
            sub = result.scalar_one_or_none()
            if not sub:
                raise ValueError("No active subscription found")
            if sub.razorpay_subscription_id:
                await self._gw.cancel_subscription(sub.razorpay_subscription_id, at_period_end)
            sub.cancel_at_period_end = at_period_end
            if not at_period_end:
                sub.status = "cancelled"
                sub.cancelled_at = datetime.now(UTC)
            await session.commit()
            return {"status": sub.status, "cancel_at_period_end": sub.cancel_at_period_end}

    async def handle_webhook(self, event_id: str, event_type: str, payload: dict, org_id: str | None) -> dict:
        async with self._db.session() as session:
            existing = await session.execute(
                select(PaymentEventModel).where(PaymentEventModel.razorpay_event_id == event_id)
            )
            if existing.scalar_one_or_none():
                return {"status": "duplicate"}
            event = PaymentEventModel(
                id=str(uuid4()),
                org_id=org_id,
                razorpay_event_id=event_id,
                event_type=event_type,
                payload=json.dumps(payload),
                processed_at=datetime.now(UTC),
                is_duplicate=False,
            )
            session.add(event)
            await session.commit()
        return {"status": "processed"}

    async def list_invoices(self, org_id: str) -> list[dict]:
        async with self._db.session() as session:
            result = await session.execute(
                select(BillingInvoiceModel)
                .where(BillingInvoiceModel.org_id == org_id)
                .order_by(BillingInvoiceModel.created_at.desc())
            )
            return [self._invoice_dict(inv) for inv in result.scalars().all()]

    def _plan_dict(self, p: SubscriptionPlanModel) -> dict:
        return {
            "id": p.id,
            "name": p.name,
            "billing_interval": p.billing_interval,
            "amount": p.amount,
            "currency": p.currency,
            "feature_tier": p.feature_tier,
            "is_active": p.is_active,
            "display_order": p.display_order,
        }

    def _subscription_dict(self, s: OrgSubscriptionModel, plan: SubscriptionPlanModel | None) -> dict:
        return {
            "id": s.id,
            "org_id": s.org_id,
            "plan": self._plan_dict(plan) if plan else None,
            "status": s.status,
            "current_period_start": s.current_period_start.isoformat() if s.current_period_start else None,
            "current_period_end": s.current_period_end.isoformat() if s.current_period_end else None,
            "cancel_at_period_end": s.cancel_at_period_end,
        }

    def _invoice_dict(self, inv: BillingInvoiceModel) -> dict:
        return {
            "id": inv.id,
            "org_id": inv.org_id,
            "amount": inv.amount,
            "currency": inv.currency,
            "status": inv.status,
            "pdf_url": inv.pdf_url,
            "created_at": inv.created_at.isoformat(),
        }
