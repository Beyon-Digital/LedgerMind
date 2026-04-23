from __future__ import annotations

from datetime import datetime
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.audit_models import ImmutableAuditLogModel

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="An immutable audit log entry recording an actor action.")
class AuditLogEntry(relay.Node):
    id: relay.NodeID[str]
    org_id: str
    entity_id: str | None
    actor_id: str
    actor_email: str
    action_type: str
    resource_id: str | None
    resource_type: str | None
    metadata: str | None
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[AuditLogEntry]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[AuditLogEntry] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(ImmutableAuditLogModel).where(
                        ImmutableAuditLogModel.id.in_(ids)
                    )
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"AuditLogEntry {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: ImmutableAuditLogModel) -> AuditLogEntry:
        return cls(
            id=row.id,
            org_id=row.org_id,
            entity_id=row.entity_id,
            actor_id=row.actor_id,
            actor_email=row.actor_email,
            action_type=row.action_type,
            resource_id=row.resource_id,
            resource_type=row.resource_type,
            metadata=row.metadata_json,
            created_at=row.created_at,
        )
