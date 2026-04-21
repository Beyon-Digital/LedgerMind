from __future__ import annotations

from abc import ABC, abstractmethod


class EmailPort(ABC):
    @abstractmethod
    async def send_otp(self, email: str, otp: str, locale: str = 'en') -> None: ...
