from __future__ import annotations

import logging

from application.ports.email_port import EmailPort

logger = logging.getLogger(__name__)


class StubEmailAdapter(EmailPort):
    async def send_otp(self, email: str, otp: str, locale: str = 'en') -> None:
        logger.info('STUB EMAIL to %s: OTP=%s (locale=%s)', email, otp, locale)
