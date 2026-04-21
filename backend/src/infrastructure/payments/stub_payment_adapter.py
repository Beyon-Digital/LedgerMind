from __future__ import annotations

import hashlib
import hmac
from uuid import uuid4

from application.ports.payment_gateway_port import PaymentGatewayPort


class StubPaymentAdapter(PaymentGatewayPort):
    async def create_subscription_plan(self, **kwargs) -> dict:
        return {"id": f"plan_{uuid4().hex[:8]}", "status": "created"}

    async def create_subscription(self, **kwargs) -> dict:
        return {"id": f"sub_{uuid4().hex[:8]}", "status": "created", "short_url": "https://rzp.io/stub/test"}

    async def create_order(self, **kwargs) -> dict:
        return {"id": f"order_{uuid4().hex[:8]}", "status": "created", "amount": kwargs.get("amount", 0)}

    async def create_payment_link(self, **kwargs) -> dict:
        return {"id": f"plink_{uuid4().hex[:8]}", "short_url": "https://rzp.io/l/stub", "status": "created"}

    async def cancel_subscription(self, subscription_id: str, cancel_at_cycle_end: bool) -> dict:
        return {"id": subscription_id, "status": "cancelled"}

    async def fetch_subscription(self, subscription_id: str) -> dict:
        return {"id": subscription_id, "status": "active"}

    def verify_webhook_signature(self, body: bytes, signature: str, secret: str) -> bool:
        expected = hmac.new(secret.encode(), body, hashlib.sha256).hexdigest()
        return hmac.compare_digest(expected, signature)
