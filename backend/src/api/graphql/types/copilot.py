from __future__ import annotations

from datetime import datetime
from typing import TYPE_CHECKING, Any, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.copilot_models import (
    CopilotMessageModel,
    CopilotSuggestionModel,
)

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type(description="A single message in an AI Copilot conversation.")
class CopilotMessage(relay.Node):
    id: relay.NodeID[str]
    entity_id: str
    role: str
    content: str
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[CopilotMessage]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[CopilotMessage] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(CopilotMessageModel).where(CopilotMessageModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"CopilotMessage {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: CopilotMessageModel) -> CopilotMessage:
        return cls(
            id=row.id,
            entity_id=row.entity_id,
            role=row.role,
            content=row.content,
            created_at=row.created_at,
        )


@strawberry.type(description="An AI-generated action suggestion awaiting human review.")
class CopilotSuggestion(relay.Node):
    id: relay.NodeID[str]
    entity_id: str
    type: str
    description: str
    status: str
    requires_approval: bool
    rationale: str | None
    ai_generated: bool
    created_at: datetime
    updated_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[CopilotSuggestion]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[CopilotSuggestion] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(CopilotSuggestionModel).where(
                        CopilotSuggestionModel.id.in_(ids)
                    )
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"CopilotSuggestion {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: CopilotSuggestionModel) -> CopilotSuggestion:
        return cls(
            id=row.id,
            entity_id=row.entity_id,
            type=row.type,
            description=row.description,
            status=row.status,
            requires_approval=row.requires_approval,
            rationale=row.rationale,
            ai_generated=row.ai_generated,
            created_at=row.created_at,
            updated_at=row.updated_at,
        )
