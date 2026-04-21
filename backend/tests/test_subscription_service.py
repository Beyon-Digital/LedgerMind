from __future__ import annotations
import pytest
from application.services.subscription_service import SubscriptionService
from infrastructure.payments.stub_payment_adapter import StubPaymentAdapter


class FakeDb:
    """Minimal fake DB that returns empty results."""
    class _Session:
        async def __aenter__(self): return self
        async def __aexit__(self, *a): pass
        async def execute(self, *a):
            class R:
                def scalar_one_or_none(self): return None
                def scalars(self):
                    class S:
                        def all(self): return []
                    return S()
            return R()
        async def get(self, model, pk): return None
        def add(self, obj): pass
        def add_all(self, objs): pass
        async def flush(self): pass
        async def commit(self): pass
        async def delete(self, obj): pass

    def session(self):
        return self._Session()


@pytest.mark.asyncio
async def test_list_plans_empty():
    db = FakeDb()
    service = SubscriptionService(db, StubPaymentAdapter())
    result = await service.list_plans()
    assert result == []


@pytest.mark.asyncio
async def test_get_subscription_none():
    db = FakeDb()
    service = SubscriptionService(db, StubPaymentAdapter())
    result = await service.get_subscription("org-123")
    assert result is None


@pytest.mark.asyncio
async def test_handle_webhook_returns_processed():
    db = FakeDb()
    service = SubscriptionService(db, StubPaymentAdapter())
    result = await service.handle_webhook("evt_001", "payment.captured", {"payload": {}}, "org-123")
    assert result["status"] == "processed"


@pytest.mark.asyncio
async def test_list_invoices_empty():
    db = FakeDb()
    service = SubscriptionService(db, StubPaymentAdapter())
    result = await service.list_invoices("org-123")
    assert result == []
