from __future__ import annotations

import logging

from application.ports.sms_port import SmsPort

logger = logging.getLogger(__name__)


class StubSmsAdapter(SmsPort):
    async def send_otp(self, phone: str, otp: str, locale: str = 'en') -> None:
        logger.info('STUB SMS to %s: OTP=%s (locale=%s)', phone, otp, locale)
