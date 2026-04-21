from __future__ import annotations

import hashlib
import hmac

import httpx

from application.ports.payment_gateway_port import PaymentGatewayPort
from config.settings import settings

RAZORPAY_BASE = "https://api.razorpay.com/v1"


class RazorpayAdapter(PaymentGatewayPort):
    def __init__(self) -> None:
        self._auth = (settings.razorpay_key_id, settings.razorpay_key_secret)

    async def _post(self, path: str, data: dict) -> dict:
        async with httpx.AsyncClient() as client:
            r = await client.post(f"{RAZORPAY_BASE}{path}", json=data, auth=self._auth, timeout=30)
            r.raise_for_status()
            return r.json()

    async def _get(self, path: str) -> dict:
        async with httpx.AsyncClient() as client:
            r = await client.get(f"{RAZORPAY_BASE}{path}", auth=self._auth, timeout=30)
            r.raise_for_status()
            return r.json()

    async def create_subscription_plan(self, *, name: str, interval: str, interval_count: int, amount: int, currency: str) -> dict:
        return await self._post("/plans", {
            "period": interval,
            "interval": interval_count,
            "item": {"name": name, "amount": amount, "currency": currency},
        })

    async def create_subscription(self, *, plan_id: str, total_count: int, quantity: int, notify_info: dict | None) -> dict:
        payload: dict = {"plan_id": plan_id, "total_count": total_count, "quantity": quantity}
        if notify_info:
            payload["notify_info"] = notify_info
        return await self._post("/subscriptions", payload)

    async def create_order(self, *, amount: int, currency: str, receipt: str, notes: dict | None) -> dict:
        return await self._post("/orders", {"amount": amount, "currency": currency, "receipt": receipt, "notes": notes or {}})

    async def create_payment_link(self, *, amount: int, currency: str, description: str, reference_id: str, callback_url: str | None, notify: dict | None) -> dict:
        payload: dict = {"amount": amount, "currency": currency, "description": description, "reference_id": reference_id}
        if callback_url:
            payload["callback_url"] = callback_url
            payload["callback_method"] = "get"
        if notify:
            payload["notify"] = notify
        return await self._post("/payment_links", payload)

    async def cancel_subscription(self, subscription_id: str, cancel_at_cycle_end: bool) -> dict:
        return await self._post(f"/subscriptions/{subscription_id}/cancel", {"cancel_at_cycle_end": 1 if cancel_at_cycle_end else 0})

    async def fetch_subscription(self, subscription_id: str) -> dict:
        return await self._get(f"/subscriptions/{subscription_id}")

    def verify_webhook_signature(self, body: bytes, signature: str, secret: str) -> bool:
        expected = hmac.new(secret.encode(), body, hashlib.sha256).hexdigest()
        return hmac.compare_digest(expected, signature)
