from __future__ import annotations

from datetime import UTC, datetime

from sqlalchemy import func, select

from application.common import SubscriptionTier
from application.feature_flags import get_flags_for_tier
from config.settings import settings
from infrastructure.database.models.copilot_models import AITokenUsageModel
from infrastructure.database.models.auth_models import OrganisationModel


class QuotaExceededError(Exception):
    """Raised when an org has exceeded its monthly AI token quota."""


def _get_limit(tier: str) -> int:
    """Return the monthly token limit for a tier. 0 = unlimited."""
    if tier == SubscriptionTier.ENTERPRISE:
        return 0  # unlimited
    if tier == SubscriptionTier.PRO:
        return settings.ai_quota_pro
    if tier == SubscriptionTier.GROWTH:
        return settings.ai_quota_growth
    return settings.ai_quota_starter


class TokenUsageService:
    def __init__(self, db) -> None:
        self._db = db

    async def get_monthly_usage(self, org_id: str) -> int:
        now = datetime.now(UTC)
        month_start = now.replace(day=1, hour=0, minute=0, second=0, microsecond=0)
        async with self._db.session() as session:
            result = await session.execute(
                select(func.coalesce(func.sum(AITokenUsageModel.total_tokens), 0))
                .where(
                    AITokenUsageModel.org_id == org_id,
                    AITokenUsageModel.created_at >= month_start,
                )
            )
            return int(result.scalar() or 0)

    async def check_quota(self, org_id: str, tier: str) -> None:
        """Raise QuotaExceededError if the org is over its monthly limit."""
        limit = _get_limit(tier)
        if limit == 0:
            return  # unlimited
        usage = await self.get_monthly_usage(org_id)
        if usage >= limit:
            raise QuotaExceededError(
                f"Monthly AI token quota exceeded for tier '{tier}'. "
                f"Used: {usage}, Limit: {limit}. Please upgrade your subscription."
            )

    async def get_usage_summary(self, org_id: str, tier: str) -> dict:
        usage = await self.get_monthly_usage(org_id)
        limit = _get_limit(tier)
        flags = get_flags_for_tier(tier)
        return {
            'org_id': org_id,
            'subscription_tier': tier,
            'current_month_tokens': usage,
            'monthly_limit': limit if limit != 0 else None,
            'unlimited': limit == 0,
            'feature_flags': {
                'copilot_chat': flags.copilot_chat,
                'ai_pipeline': flags.ai_pipeline,
                'ai_optimization': flags.ai_optimization,
                'digital_signing': flags.digital_signing,
                'tax_filing': flags.tax_filing,
                'pro_mode': flags.pro_mode,
                'mna_analysis': flags.mna_analysis,
            },
        }
