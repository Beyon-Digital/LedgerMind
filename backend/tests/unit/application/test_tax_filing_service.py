from __future__ import annotations

import pytest
from application.services.tax_filing_service import TaxFilingService


class MockDB:
    class _Session:
        def __init__(self) -> None:
            self._data: dict = {}

        async def __aenter__(self):
            return self

        async def __aexit__(self, *args):
            pass

        def add(self, obj):
            self._data[obj.id] = obj

        async def commit(self):
            pass

        async def refresh(self, obj):
            from datetime import UTC, datetime
            if not obj.created_at:
                obj.created_at = datetime.now(UTC)
            if not obj.updated_at:
                obj.updated_at = datetime.now(UTC)

        async def get(self, model_cls, pk):
            return self._data.get(pk)

        async def execute(self, stmt):
            class R:
                def scalars(self):
                    return self

                def all(self):
                    return []
            return R()

    def session(self):
        return self._Session()


@pytest.mark.asyncio
async def test_prepare_filing_creates_draft():
    db = MockDB()
    service = TaxFilingService(db)
    result = await service.prepare_filing(
        entity_id='ent-1',
        org_id='org-1',
        period_start='2026-01-01',
        period_end='2026-03-31',
        jurisdiction='AU',
    )
    assert result['status'] == 'draft'
    assert result['filing_type'] == 'BAS'
    assert result['jurisdiction'] == 'AU'


@pytest.mark.asyncio
async def test_approve_filing_changes_status():
    from infrastructure.database.models.tax_models import TaxFilingModel
    from datetime import UTC, datetime
    db = MockDB()

    model = TaxFilingModel(
        id='f-1',
        org_id='org-1',
        entity_id='ent-1',
        jurisdiction='AU',
        period_start='2026-01-01',
        period_end='2026-03-31',
        filing_type='BAS',
        status='draft',
        filing_data_json={},
        created_at=datetime.now(UTC),
        updated_at=datetime.now(UTC),
    )

    class TargetedDB:
        class _S:
            def __init__(self, data):
                self._data = data
            async def __aenter__(self): return self
            async def __aexit__(self, *args): pass
            def add(self, obj): self._data[obj.id] = obj
            async def commit(self): pass
            async def refresh(self, obj): pass
            async def get(self, cls, pk): return self._data.get(pk)
            async def execute(self, stmt):
                class R:
                    def scalars(self_): return self_
                    def all(self_): return []
                return R()
        def __init__(self, data): self._data = data
        def session(self): return self._S(self._data)

    tdb = TargetedDB({'f-1': model})
    service = TaxFilingService(tdb)
    result = await service.approve_filing('f-1', 'user-1')
    assert result['status'] == 'pending_approval'
