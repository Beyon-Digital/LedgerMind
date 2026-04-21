from __future__ import annotations

from dataclasses import dataclass, field
from datetime import UTC, datetime
from enum import StrEnum


class JournalEntryStatus(StrEnum):
    DRAFT = 'DRAFT'
    POSTED = 'POSTED'
    VOIDED = 'VOIDED'


class AccountType(StrEnum):
    ASSET = 'ASSET'
    LIABILITY = 'LIABILITY'
    EQUITY = 'EQUITY'
    REVENUE = 'REVENUE'
    EXPENSE = 'EXPENSE'


class Role(StrEnum):
    ORG_ADMIN = 'org:admin'
    ENTITY_CONTROLLER = 'entity:controller'
    TEAM_ACCOUNTANT = 'team:accountant'
    TEAM_VIEWER = 'team:viewer'
    AUDIT_READER = 'audit:reader'


class SubscriptionTier(StrEnum):
    STARTER = 'starter'
    GROWTH = 'growth'
    PRO = 'pro'
    ENTERPRISE = 'enterprise'


@dataclass(slots=True)
class ActorMetadata:
    user_id: str
    org_id: str
    entity_ids: list[str]
    roles: list[str]
    email: str = ''
    team_id: str | None = None
    issued_at: datetime = field(default_factory=lambda: datetime.now(UTC))

    def can_access_entity(self, entity_id: str | None) -> bool:
        return entity_id is None or entity_id in self.entity_ids

    def has_any_role(self, *roles: str) -> bool:
        return any(role in self.roles for role in roles)
