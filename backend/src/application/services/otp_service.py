from __future__ import annotations

import hashlib
import hmac
import random
import string
from datetime import UTC, datetime, timedelta
from uuid import uuid4

from sqlalchemy import select

from application.ports.email_port import EmailPort
from application.ports.sms_port import SmsPort
from infrastructure.database.models.otp_models import OtpTokenModel

OTP_TTL_MINUTES = 10
MAX_ATTEMPTS = 3
OTP_HMAC_SECRET = 'otp-salt'  # rotated via ENCRYPTION_KEY in prod


def _hash_otp(otp: str) -> str:
    return hmac.new(OTP_HMAC_SECRET.encode(), otp.encode(), hashlib.sha256).hexdigest()


def _generate_otp(length: int = 6) -> str:
    return ''.join(random.choices(string.digits, k=length))


class OtpService:
    def __init__(self, db, sms: SmsPort, email: EmailPort | None = None) -> None:
        self._db = db
        self._sms = sms
        self._email = email

    async def request_otp(self, target: str, purpose: str, locale: str = 'en') -> str:
        """Generate and send OTP. Returns otp (for testing); in prod only the transport delivers it."""
        async with self._db.session() as session:
            now = datetime.now(UTC)
            otp = _generate_otp()
            token_hash = _hash_otp(otp)
            record = OtpTokenModel(
                id=str(uuid4()),
                target=target.lower(),
                purpose=purpose,
                token_hash=token_hash,
                attempts=0,
                expires_at=now + timedelta(minutes=OTP_TTL_MINUTES),
            )
            session.add(record)
            await session.commit()

        if target.startswith('+'):
            await self._sms.send_otp(target, otp, locale)
        elif self._email is not None:
            await self._email.send_otp(target, otp, locale)

        return otp  # caller does NOT expose this to client in prod

    async def verify_otp(self, target: str, otp: str, purpose: str) -> bool:
        async with self._db.session() as session:
            now = datetime.now(UTC)
            result = await session.execute(
                select(OtpTokenModel).where(
                    OtpTokenModel.target == target.lower(),
                    OtpTokenModel.purpose == purpose,
                    OtpTokenModel.used_at == None,
                    OtpTokenModel.expires_at > now,
                ).order_by(OtpTokenModel.created_at.desc())
            )
            record = result.scalar_one_or_none()
            if not record:
                return False
            record.attempts = (record.attempts or 0) + 1
            if record.attempts > MAX_ATTEMPTS:
                await session.commit()
                return False
            expected_hash = _hash_otp(otp)
            if not hmac.compare_digest(expected_hash, record.token_hash):
                await session.commit()
                return False
            record.used_at = now
            await session.commit()
            return True
