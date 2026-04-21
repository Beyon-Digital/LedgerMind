from __future__ import annotations

from dataclasses import dataclass

from application.common import SubscriptionTier


@dataclass
class FeatureFlags:
    copilot_chat: bool = False
    ai_pipeline: bool = False
    ai_optimization: bool = False
    digital_signing: bool = False
    tax_filing: bool = False
    pro_mode: bool = False
    mna_analysis: bool = False


_TIER_FLAGS: dict[str, FeatureFlags] = {
    SubscriptionTier.STARTER: FeatureFlags(
        copilot_chat=True,
        ai_pipeline=False,
        ai_optimization=False,
        digital_signing=False,
        tax_filing=False,
        pro_mode=False,
        mna_analysis=False,
    ),
    SubscriptionTier.GROWTH: FeatureFlags(
        copilot_chat=True,
        ai_pipeline=True,
        ai_optimization=False,
        digital_signing=False,
        tax_filing=False,
        pro_mode=False,
        mna_analysis=False,
    ),
    SubscriptionTier.PRO: FeatureFlags(
        copilot_chat=True,
        ai_pipeline=True,
        ai_optimization=True,
        digital_signing=True,
        tax_filing=True,
        pro_mode=True,
        mna_analysis=True,
    ),
    SubscriptionTier.ENTERPRISE: FeatureFlags(
        copilot_chat=True,
        ai_pipeline=True,
        ai_optimization=True,
        digital_signing=True,
        tax_filing=True,
        pro_mode=True,
        mna_analysis=True,
    ),
}


def get_flags_for_tier(tier: str) -> FeatureFlags:
    """Return FeatureFlags for the given subscription tier string."""
    return _TIER_FLAGS.get(tier, _TIER_FLAGS[SubscriptionTier.STARTER])


def flags_as_dict(flags: FeatureFlags) -> dict[str, bool]:
    return {
        'copilot_chat': flags.copilot_chat,
        'ai_pipeline': flags.ai_pipeline,
        'ai_optimization': flags.ai_optimization,
        'digital_signing': flags.digital_signing,
        'tax_filing': flags.tax_filing,
        'pro_mode': flags.pro_mode,
        'mna_analysis': flags.mna_analysis,
    }
