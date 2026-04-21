from __future__ import annotations
import pytest
from application.services.otp_service import OtpService, _generate_otp, _hash_otp
from infrastructure.email.stub_email_adapter import StubEmailAdapter
from infrastructure.sms.stub_sms_adapter import StubSmsAdapter
from datetime import UTC, datetime, timedelta


def test_generate_otp_is_6_digits():
    otp = _generate_otp()
    assert len(otp) == 6
    assert otp.isdigit()


def test_hash_otp_deterministic():
    assert _hash_otp("123456") == _hash_otp("123456")
    assert _hash_otp("123456") != _hash_otp("654321")


class FakeOtpDb:
    def __init__(self, existing_record=None):
        self._record = existing_record
        self.saved = []

    class _Session:
        def __init__(self, parent):
            self._parent = parent
        async def __aenter__(self): return self
        async def __aexit__(self, *a): pass
        async def execute(self, *a):
            class R:
                def __init__(self, rec):
                    self._rec = rec
                def scalar_one_or_none(self): return self._rec
            return R(self._parent._record)
        def add(self, obj):
            self._parent.saved.append(obj)
            self._parent._record = obj
        async def commit(self): pass

    def session(self):
        return self._Session(self)


@pytest.mark.asyncio
async def test_request_otp_sends_sms():
    db = FakeOtpDb()
    sms = StubSmsAdapter()
    service = OtpService(db, sms)
    otp = await service.request_otp("+1234567890", "login", "en")
    assert len(otp) == 6
    assert len(db.saved) == 1


@pytest.mark.asyncio
async def test_request_otp_email_path_uses_email_adapter():
    """When the target is an email address the email adapter must be called."""
    db = FakeOtpDb()

    sent_emails: list[str] = []

    class SpyEmailAdapter(StubEmailAdapter):
        async def send_otp(self, email: str, otp: str, locale: str = 'en') -> None:
            sent_emails.append(email)

    service = OtpService(db, StubSmsAdapter(), SpyEmailAdapter())
    otp = await service.request_otp("user@example.com", "login", "en")
    assert len(otp) == 6
    assert len(db.saved) == 1
    assert sent_emails == ["user@example.com"]


@pytest.mark.asyncio
async def test_request_otp_email_path_no_adapter_does_not_raise():
    """When no email adapter is wired the service should not raise."""
    db = FakeOtpDb()
    service = OtpService(db, StubSmsAdapter())  # no email adapter
    otp = await service.request_otp("user@example.com", "login", "en")
    assert len(otp) == 6
    assert len(db.saved) == 1


@pytest.mark.asyncio
async def test_verify_otp_valid():
    from infrastructure.database.models.otp_models import OtpTokenModel
    now = datetime.now(UTC)
    otp = "123456"
    record = OtpTokenModel(
        id="test-id",
        target="+1234567890",
        purpose="login",
        token_hash=_hash_otp(otp),
        attempts=0,
        expires_at=now + timedelta(minutes=5),
        used_at=None,
        created_at=now,
    )
    db = FakeOtpDb(existing_record=record)
    service = OtpService(db, StubSmsAdapter())
    result = await service.verify_otp("+1234567890", otp, "login")
    assert result is True


@pytest.mark.asyncio
async def test_verify_otp_wrong_code():
    from infrastructure.database.models.otp_models import OtpTokenModel
    now = datetime.now(UTC)
    record = OtpTokenModel(
        id="test-id",
        target="+1234567890",
        purpose="login",
        token_hash=_hash_otp("999999"),
        attempts=0,
        expires_at=now + timedelta(minutes=5),
        used_at=None,
        created_at=now,
    )
    db = FakeOtpDb(existing_record=record)
    service = OtpService(db, StubSmsAdapter())
    result = await service.verify_otp("+1234567890", "123456", "login")
    assert result is False


@pytest.mark.asyncio
async def test_verify_otp_no_record():
    db = FakeOtpDb(existing_record=None)
    service = OtpService(db, StubSmsAdapter())
    result = await service.verify_otp("+1234567890", "123456", "login")
    assert result is False
