from __future__ import annotations

from abc import ABC, abstractmethod


class SmsPort(ABC):
    @abstractmethod
    async def send_otp(self, phone: str, otp: str, locale: str = 'en') -> None: ...
