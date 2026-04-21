from __future__ import annotations

from application.common import SubscriptionTier
from application.feature_flags import FeatureFlags, get_flags_for_tier


def test_starter_flags() -> None:
    flags = get_flags_for_tier(SubscriptionTier.STARTER)
    assert flags.copilot_chat is True
    assert flags.ai_pipeline is False
    assert flags.tax_filing is False
    assert flags.pro_mode is False


def test_growth_flags() -> None:
    flags = get_flags_for_tier(SubscriptionTier.GROWTH)
    assert flags.copilot_chat is True
    assert flags.ai_pipeline is True
    assert flags.ai_optimization is False
    assert flags.tax_filing is False


def test_pro_flags() -> None:
    flags = get_flags_for_tier(SubscriptionTier.PRO)
    assert flags.copilot_chat is True
    assert flags.ai_pipeline is True
    assert flags.ai_optimization is True
    assert flags.tax_filing is True
    assert flags.pro_mode is True


def test_enterprise_flags() -> None:
    flags = get_flags_for_tier(SubscriptionTier.ENTERPRISE)
    assert flags.mna_analysis is True
    assert flags.digital_signing is True


def test_unknown_tier_defaults_to_starter() -> None:
    flags = get_flags_for_tier('unknown')
    assert flags.copilot_chat is True
    assert flags.ai_pipeline is False
