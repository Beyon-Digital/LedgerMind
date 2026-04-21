from __future__ import annotations

import pytest
from application.services.token_usage_service import QuotaExceededError, TokenUsageService, _get_limit
from application.common import SubscriptionTier


def test_get_limit_starter() -> None:
    from config.settings import settings
    assert _get_limit(SubscriptionTier.STARTER) == settings.ai_quota_starter


def test_get_limit_pro() -> None:
    from config.settings import settings
    assert _get_limit(SubscriptionTier.PRO) == settings.ai_quota_pro


def test_get_limit_enterprise_is_unlimited() -> None:
    assert _get_limit(SubscriptionTier.ENTERPRISE) == 0
