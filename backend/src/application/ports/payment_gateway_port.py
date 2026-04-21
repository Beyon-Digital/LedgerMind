from __future__ import annotations

from abc import ABC, abstractmethod


class PaymentGatewayPort(ABC):
    @abstractmethod
    async def create_subscription_plan(self, *, name: str, interval: str, interval_count: int, amount: int, currency: str) -> dict: ...

    @abstractmethod
    async def create_subscription(self, *, plan_id: str, total_count: int, quantity: int, notify_info: dict | None) -> dict: ...

    @abstractmethod
    async def create_order(self, *, amount: int, currency: str, receipt: str, notes: dict | None) -> dict: ...

    @abstractmethod
    async def create_payment_link(self, *, amount: int, currency: str, description: str, reference_id: str, callback_url: str | None, notify: dict | None) -> dict: ...

    @abstractmethod
    async def cancel_subscription(self, subscription_id: str, cancel_at_cycle_end: bool) -> dict: ...

    @abstractmethod
    async def fetch_subscription(self, subscription_id: str) -> dict: ...

    @abstractmethod
    def verify_webhook_signature(self, body: bytes, signature: str, secret: str) -> bool: ...
