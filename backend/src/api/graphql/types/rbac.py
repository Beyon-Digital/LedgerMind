from __future__ import annotations

from datetime import datetime
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.rbac_models import (
    PermissionModel,
    RolePresetModel,
    UserRoleAssignmentModel,
)
from infrastructure.database.models.membership_models import OrganisationMembershipModel
from infrastructure.database.models.auth_models import UserModel

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="A granular permission (module + action pair).")
class Permission(relay.Node):
    id: relay.NodeID[str]
    module: str
    action: str
    description: str

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[Permission]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[Permission] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(PermissionModel).where(PermissionModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"Permission {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: PermissionModel) -> Permission:
        return cls(
            id=row.id,
            module=row.module,
            action=row.action,
            description=row.description,
        )


@strawberry.type(description="A named role preset grouping a set of permissions.")
class RolePreset(relay.Node):
    id: relay.NodeID[str]
    org_id: str | None
    name: str
    description: str
    is_system: bool
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[RolePreset]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[RolePreset] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(RolePresetModel).where(RolePresetModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"RolePreset {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: RolePresetModel) -> RolePreset:
        return cls(
            id=row.id,
            org_id=row.org_id,
            name=row.name,
            description=row.description,
            is_system=row.is_system,
            created_at=row.created_at,
        )


@strawberry.type(description="A member of an organisation with their role assignment.")
class Member(relay.Node):
    id: relay.NodeID[str]
    user_id: str
    org_id: str
    entity_id: str | None
    preset_id: str
    granted_by: str | None
    granted_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[Member]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[Member] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(UserRoleAssignmentModel).where(
                        UserRoleAssignmentModel.id.in_(ids)
                    )
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"Member {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: UserRoleAssignmentModel) -> Member:
        return cls(
            id=row.id,
            user_id=row.user_id,
            org_id=row.org_id,
            entity_id=row.entity_id,
            preset_id=row.preset_id,
            granted_by=row.granted_by,
            granted_at=row.granted_at,
        )
