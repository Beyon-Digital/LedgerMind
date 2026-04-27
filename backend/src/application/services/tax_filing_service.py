from __future__ import annotations

import json
from datetime import UTC, datetime
from uuid import uuid4

from sqlalchemy import select

from application.ai.signatures import DSPY_AVAILABLE
from config.settings import settings
from infrastructure.database.models.tax_models import TaxFilingModel


class TaxFilingService:
    def __init__(self, db, llm=None) -> None:
        self._db = db
        self._llm = llm

    async def prepare_filing(
        self, *, entity_id: str, org_id: str, period_start: str, period_end: str, jurisdiction: str
    ) -> dict:
        """Prepare a draft tax filing using DSPy TaxFilingPipeline (or stub when DSPy off)."""
        filing_data: dict = {}
        if settings.ai_feature_flag and settings.dspy_enabled and DSPY_AVAILABLE:
            try:
                from application.ai.modules import TaxFilingPipeline
                pipeline = TaxFilingPipeline()
                result = pipeline.forward(
                    period_start=period_start,
                    period_end=period_end,
                    entity_financials=json.dumps({'entity_id': entity_id}),
                    jurisdiction=jurisdiction,
                )
                try:
                    filing_data = json.loads(result.filing_data_json)
                except (json.JSONDecodeError, TypeError):
                    filing_data = {'raw': result.filing_data_json}
            except Exception:
                filing_data = {'status': 'stub', 'jurisdiction': jurisdiction}
        else:
            filing_data = {'status': 'stub', 'jurisdiction': jurisdiction, 'period_start': period_start, 'period_end': period_end}

        filing_type_map = {'AU': 'BAS', 'US': '1040', 'UK': 'VAT', 'EU': 'VAT', 'IN': 'GST'}
        filing_type = filing_type_map.get(jurisdiction.upper(), 'TAX')

        model = TaxFilingModel(
            id=str(uuid4()),
            org_id=org_id,
            entity_id=entity_id,
            jurisdiction=jurisdiction.upper(),
            period_start=period_start,
            period_end=period_end,
            filing_type=filing_type,
            status='draft',
            filing_data_json=filing_data,
        )
        async with self._db.session() as session:
            session.add(model)
            await session.commit()
            await session.refresh(model)
        return self._serialize(model)

    async def approve_filing(self, org_id: str, filing_id: str, approver_id: str) -> dict:
        async with self._db.session() as session:
            model = (await session.execute(select(TaxFilingModel).where(TaxFilingModel.id == filing_id, TaxFilingModel.org_id == org_id))).scalar_one_or_none()
            if model is None:
                raise ValueError('Filing not found')
            if model.status != 'draft':
                raise ValueError(f"Cannot approve filing in status '{model.status}'")
            model.status = 'pending_approval'
            model.approver_id = approver_id
            model.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(model)
        return self._serialize(model)

    async def submit_filing(self, org_id: str, filing_id: str, approver_id: str, tax_port) -> dict:
        async with self._db.session() as session:
            model = (await session.execute(select(TaxFilingModel).where(TaxFilingModel.id == filing_id, TaxFilingModel.org_id == org_id))).scalar_one_or_none()
            if model is None:
                raise ValueError('Filing not found')
            if model.status != 'pending_approval':
                raise ValueError(f"Filing must be in 'pending_approval' status before submission. Current: '{model.status}'")
            result = await tax_port.submit_filing(
                entity_id=model.entity_id,
                period=None,
                filing_data=model.filing_data_json,
                approver_id=approver_id,
            )
            model.status = 'submitted'
            model.filing_reference = result.get('filing_reference')
            model.submitted_at = datetime.now(UTC)
            model.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(model)
        return self._serialize(model)

    async def list_filings(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(
                select(TaxFilingModel)
                .where(TaxFilingModel.org_id == org_id, TaxFilingModel.entity_id == entity_id)
                .order_by(TaxFilingModel.created_at.desc())
            )).scalars().all()
            return [self._serialize(row) for row in rows]

    async def get_filing(self, org_id: str, filing_id: str) -> dict:
        async with self._db.session() as session:
            model = (await session.execute(select(TaxFilingModel).where(TaxFilingModel.id == filing_id, TaxFilingModel.org_id == org_id))).scalar_one_or_none()
            if model is None:
                raise ValueError('Filing not found')
            return self._serialize(model)

    def _serialize(self, model: TaxFilingModel) -> dict:
        return {
            'id': model.id,
            'entity_id': model.entity_id,
            'org_id': model.org_id,
            'jurisdiction': model.jurisdiction,
            'period_start': model.period_start,
            'period_end': model.period_end,
            'filing_type': model.filing_type,
            'status': model.status,
            'filing_data': model.filing_data_json,
            'filing_reference': model.filing_reference,
            'approver_id': model.approver_id,
            'submitted_at': model.submitted_at.isoformat() if model.submitted_at else None,
            'created_at': model.created_at.isoformat() if model.created_at else None,
        }
