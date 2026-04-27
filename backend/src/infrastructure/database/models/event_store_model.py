from __future__ import annotations

from datetime import UTC, datetime

from sqlalchemy import JSON, DateTime, String, Text
from sqlalchemy.orm import Mapped, mapped_column

from infrastructure.database.base import Base


class DomainEventRecord(Base):
    __tablename__ = 'financial_domain_events'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(String(36), index=True)
    entity_id: Mapped[str | None] = mapped_column(String(36), nullable=True, index=True)
    aggregate_id: Mapped[str] = mapped_column(String(36), index=True)
    aggregate_type: Mapped[str] = mapped_column(String(100), index=True)
    event_type: Mapped[str] = mapped_column(String(100), index=True)
    event_version: Mapped[int] = mapped_column()
    payload: Mapped[dict] = mapped_column(JSON)
    metadata_json: Mapped[dict] = mapped_column("metadata", JSON)
    occurred_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC), index=True)
    correlation_id: Mapped[str | None] = mapped_column(Text(), nullable=True)
    causation_id: Mapped[str | None] = mapped_column(Text(), nullable=True)
    stream_namespace: Mapped[str] = mapped_column(String(64), default='accounting', index=True)
    stream_metadata: Mapped[dict] = mapped_column(JSON, default=dict)
