from __future__ import annotations

from datetime import datetime
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.auth_models import (
    LegalEntityModel,
    OrganisationModel,
    UserModel,
)
from infrastructure.database.models.membership_models import OrganisationMembershipModel

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="An organisation (top-level multi-tenant root).")
class Organisation(relay.Node):
    id: relay.NodeID[str]
    name: str
    country_code: str
    subscription_tier: str
    legal_type: str | None
    industry: str | None
    timezone: str | None
    is_active: bool
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[Organisation]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[Organisation] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(OrganisationModel).where(OrganisationModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"Organisation {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: OrganisationModel) -> Organisation:
        return cls(
            id=row.id,
            name=row.name,
            country_code=row.country_code,
            subscription_tier=row.subscription_tier or "starter",
            legal_type=row.legal_type,
            industry=row.industry,
            timezone=row.timezone or "UTC",
            is_active=row.is_active,
            created_at=row.created_at,
        )


@strawberry.type(description="A legal entity (subsidiary / operating company) within an org.")
class LegalEntity(relay.Node):
    id: relay.NodeID[str]
    org_id: str
    name: str
    jurisdiction: str
    base_currency: str
    legal_form: str | None
    industry: str | None
    fiscal_year_start: str | None
    fiscal_year_end: str | None
    is_active: bool
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[LegalEntity]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[LegalEntity] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(LegalEntityModel).where(LegalEntityModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"LegalEntity {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: LegalEntityModel) -> LegalEntity:
        return cls(
            id=row.id,
            org_id=row.org_id,
            name=row.name,
            jurisdiction=row.jurisdiction,
            base_currency=row.base_currency,
            legal_form=row.legal_form,
            industry=row.industry,
            fiscal_year_start=row.fiscal_year_start,
            fiscal_year_end=row.fiscal_year_end,
            is_active=row.is_active,
            created_at=row.created_at,
        )


@strawberry.type(description="A user belonging to an organisation.")
class User(relay.Node):
    id: relay.NodeID[str]
    org_id: str
    email: str
    full_name: str
    preferred_mode: str
    is_active: bool
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[User]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[User] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(UserModel).where(UserModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"User {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: UserModel) -> User:
        return cls(
            id=row.id,
            org_id=row.org_id,
            email=row.email,
            full_name=row.full_name,
            preferred_mode=row.preferred_mode,
            is_active=row.is_active,
            created_at=row.created_at,
        )


@strawberry.type(description="Membership link between a user and an organisation.")
class OrganisationMembership(relay.Node):
    id: relay.NodeID[str]
    user_id: str
    org_id: str
    status: str
    is_default: bool
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[OrganisationMembership]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[OrganisationMembership] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(OrganisationMembershipModel).where(
                        OrganisationMembershipModel.id.in_(ids)
                    )
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"OrganisationMembership {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: OrganisationMembershipModel) -> OrganisationMembership:
        return cls(
            id=row.id,
            user_id=row.user_id,
            org_id=row.org_id,
            status=row.status,
            is_default=row.is_default,
            created_at=row.created_at,
        )
