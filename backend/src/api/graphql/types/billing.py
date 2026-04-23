from __future__ import annotations

from datetime import datetime
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.billing_models import (
    OrgSubscriptionModel,
    SubscriptionPlanModel,
)

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="A subscription plan offered to organisations.")
class BillingPlan(relay.Node):
    id: relay.NodeID[str]
    name: str
    billing_interval: str
    amount: int
    currency: str
    feature_tier: str
    is_active: bool
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[BillingPlan]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[BillingPlan] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(SubscriptionPlanModel).where(SubscriptionPlanModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"BillingPlan {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: SubscriptionPlanModel) -> BillingPlan:
        return cls(
            id=row.id,
            name=row.name,
            billing_interval=row.billing_interval,
            amount=row.amount,
            currency=row.currency,
            feature_tier=row.feature_tier,
            is_active=row.is_active,
            created_at=row.created_at,
        )


@strawberry.type(description="An organisation's active subscription to a billing plan.")
class OrgSubscription(relay.Node):
    id: relay.NodeID[str]
    org_id: str
    plan_id: str
    status: str
    current_period_start: datetime | None
    current_period_end: datetime | None
    trial_ends_at: datetime | None
    cancelled_at: datetime | None
    cancel_at_period_end: bool
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[OrgSubscription]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[OrgSubscription] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(OrgSubscriptionModel).where(OrgSubscriptionModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"OrgSubscription {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: OrgSubscriptionModel) -> OrgSubscription:
        return cls(
            id=row.id,
            org_id=row.org_id,
            plan_id=row.plan_id,
            status=row.status,
            current_period_start=row.current_period_start,
            current_period_end=row.current_period_end,
            trial_ends_at=row.trial_ends_at,
            cancelled_at=row.cancelled_at,
            cancel_at_period_end=row.cancel_at_period_end,
            created_at=row.created_at,
        )


@strawberry.type(description="Current credit balance for an organisation (read-only summary).")
class CreditBalance:
    org_id: str
    credits_balance: int
    credits_used_month: int
    period_start: datetime | None
    period_end: datetime | None


@strawberry.type(description="Usage metrics for a single feature within a billing period.")
class FeatureUsage:
    org_id: str
    feature_key: str
    credits_consumed: int
    call_count: int
