from __future__ import annotations

from datetime import UTC, datetime

from sqlalchemy import DateTime, Float, JSON, String, Text
from sqlalchemy.orm import Mapped, mapped_column

from infrastructure.database.base import Base


class TaxFilingModel(Base):
    __tablename__ = 'tax_filings'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str] = mapped_column(String(36), index=True)
    entity_id: Mapped[str] = mapped_column(String(36), index=True)
    jurisdiction: Mapped[str] = mapped_column(String(32), index=True)
    period_start: Mapped[str] = mapped_column(String(16))
    period_end: Mapped[str] = mapped_column(String(16))
    filing_type: Mapped[str] = mapped_column(String(32))  # BAS/VAT/GST/1040/ITR
    status: Mapped[str] = mapped_column(String(32), index=True, default='draft')  # draft/pending_approval/submitted/accepted/rejected
    filing_data_json: Mapped[dict] = mapped_column('filing_data', JSON, default=dict)
    filing_reference: Mapped[str | None] = mapped_column(String(128), nullable=True)
    approver_id: Mapped[str | None] = mapped_column(String(36), nullable=True)
    submitted_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC), onupdate=lambda: datetime.now(UTC))


class AITrainingExampleModel(Base):
    __tablename__ = 'ai_training_examples'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    module_name: Mapped[str] = mapped_column(String(128), index=True)
    inputs_json: Mapped[dict] = mapped_column('inputs', JSON, default=dict)
    outputs_json: Mapped[dict] = mapped_column('outputs', JSON, default=dict)
    quality_score: Mapped[float] = mapped_column(Float, default=1.0)
    org_id: Mapped[str | None] = mapped_column(String(36), nullable=True)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))


class AICompiledProgramModel(Base):
    __tablename__ = 'ai_compiled_programs'

    id: Mapped[str] = mapped_column(String(36), primary_key=True)
    org_id: Mapped[str | None] = mapped_column(String(36), nullable=True, index=True)
    entity_id: Mapped[str | None] = mapped_column(String(36), nullable=True, index=True)
    module_name: Mapped[str] = mapped_column(String(128), index=True)
    compiled_json: Mapped[dict] = mapped_column('compiled', JSON, default=dict)
    is_active: Mapped[bool] = mapped_column(default=False)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), default=lambda: datetime.now(UTC))
