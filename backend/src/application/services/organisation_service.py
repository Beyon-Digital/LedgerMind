from __future__ import annotations

from datetime import UTC, datetime
from uuid import uuid4

from sqlalchemy import select

from application.common import ActorMetadata
from application.feature_flags import flags_as_dict, get_flags_for_tier
from application.security import create_access_token, create_refresh_token
from infrastructure.database.models.auth_models import LegalEntityModel, OrganisationModel, UserModel
from infrastructure.database.models.membership_models import OrganisationMembershipModel
from infrastructure.database.models.rbac_models import UserRoleAssignmentModel


class OrganisationService:
    def __init__(self, db) -> None:
        self._db = db

    async def list_orgs(self, user_id: str) -> list[dict]:
        async with self._db.session() as session:
            result = await session.execute(
                select(OrganisationMembershipModel).where(
                    OrganisationMembershipModel.user_id == user_id,
                    OrganisationMembershipModel.status == "active",
                )
            )
            memberships = result.scalars().all()
            orgs = []
            for m in memberships:
                org = await session.get(OrganisationModel, m.org_id)
                if org and org.is_active:
                    orgs.append(self._org_dict(org))
            return orgs

    async def get_org(self, org_id: str, user_id: str) -> dict:
        async with self._db.session() as session:
            org = await session.get(OrganisationModel, org_id)
            if not org:
                raise ValueError("Organisation not found")
            return self._org_dict(org)

    async def create_org(self, *, user_id: str, name: str, country_code: str = "US", legal_type: str | None = None, industry: str | None = None, timezone: str = "UTC") -> dict:
        async with self._db.session() as session:
            org = OrganisationModel(
                id=str(uuid4()),
                name=name,
                country_code=country_code,
                legal_type=legal_type,
                industry=industry,
                timezone=timezone,
                tax_adapter="australia_ato" if country_code == "AU" else "us_irs",
            )
            session.add(org)
            await session.flush()
            membership = OrganisationMembershipModel(
                id=str(uuid4()),
                user_id=user_id,
                org_id=org.id,
                status="active",
                is_default=False,
                accepted_at=datetime.now(UTC),
            )
            session.add(membership)
            await session.commit()
            return self._org_dict(org)

    async def update_org(self, org_id: str, *, data: dict) -> dict:
        async with self._db.session() as session:
            org = await session.get(OrganisationModel, org_id)
            if not org:
                raise ValueError("Organisation not found")
            allowed_fields = {
                "name", "country_code", "legal_type", "industry", "timezone",
                "address_line1", "address_line2", "address_city", "address_state",
                "address_postcode", "logo_url",
            }
            for field, value in data.items():
                if field in allowed_fields:
                    setattr(org, field, value)
            await session.commit()
            return self._org_dict(org)

    async def switch_org(self, user_id: str, org_id: str) -> dict:
        """Re-issue tokens with the new active_org_id."""
        async with self._db.session() as session:
            membership = await session.execute(
                select(OrganisationMembershipModel).where(
                    OrganisationMembershipModel.user_id == user_id,
                    OrganisationMembershipModel.org_id == org_id,
                    OrganisationMembershipModel.status == "active",
                )
            )
            if not membership.scalar_one_or_none():
                raise ValueError("Not a member of this organisation")
            user = await session.get(UserModel, user_id)
            org = await session.get(OrganisationModel, org_id)
            entities = (
                await session.execute(select(LegalEntityModel).where(LegalEntityModel.org_id == org_id))
            ).scalars().all()
            actor = ActorMetadata(
                user_id=user.id,
                org_id=org.id,
                entity_ids=[e.id for e in entities],
                roles=[r for r in (user.roles or "").split(",") if r],
                email=user.email,
            )
            return {
                "access_token": create_access_token(actor),
                "refresh_token": create_refresh_token(user.id, org.id),
                "user": {"id": user.id, "email": user.email, "name": user.full_name, "orgId": org.id},
                "organisation": {
                    "id": org.id,
                    "name": org.name,
                    "subscription_tier": org.subscription_tier,
                    "feature_flags": flags_as_dict(get_flags_for_tier(org.subscription_tier)),
                    "entities": [
                        {"id": e.id, "name": e.name, "jurisdiction": e.jurisdiction, "baseCurrency": e.base_currency}
                        for e in entities
                    ],
                },
            }

    async def list_entities(self, org_id: str) -> list[dict]:
        async with self._db.session() as session:
            result = await session.execute(
                select(LegalEntityModel).where(
                    LegalEntityModel.org_id == org_id,
                    LegalEntityModel.is_active == True,
                )
            )
            return [self._entity_dict(e) for e in result.scalars().all()]

    async def create_entity(self, org_id: str, *, name: str, jurisdiction: str, base_currency: str, legal_form: str | None = None, industry: str | None = None, fiscal_year_start: str | None = None) -> dict:
        async with self._db.session() as session:
            entity = LegalEntityModel(
                id=str(uuid4()),
                org_id=org_id,
                name=name,
                jurisdiction=jurisdiction,
                base_currency=base_currency,
                legal_form=legal_form,
                industry=industry,
                fiscal_year_start=fiscal_year_start,
            )
            session.add(entity)
            await session.commit()
            return self._entity_dict(entity)

    async def update_entity(self, entity_id: str, *, data: dict) -> dict:
        async with self._db.session() as session:
            entity = await session.get(LegalEntityModel, entity_id)
            if not entity:
                raise ValueError("Entity not found")
            allowed = {
                "name", "jurisdiction", "base_currency", "legal_form", "industry",
                "address_line1", "address_city", "address_country", "tax_registration_number",
                "fiscal_year_start",
            }
            # Map financial_year_end -> fiscal_year_end to align with model column name
            if "financial_year_end" in data:
                data = dict(data)
                data["fiscal_year_end"] = data.pop("financial_year_end")
            allowed.add("fiscal_year_end")
            for k, v in data.items():
                if k in allowed:
                    setattr(entity, k, v)
            await session.commit()
            return self._entity_dict(entity)

    async def delete_entity(self, entity_id: str) -> None:
        async with self._db.session() as session:
            entity = await session.get(LegalEntityModel, entity_id)
            if not entity:
                raise ValueError("Entity not found")
            entity.is_active = False
            await session.commit()

    def _org_dict(self, org: OrganisationModel) -> dict:
        return {
            "id": org.id,
            "name": org.name,
            "country_code": org.country_code,
            "legal_type": getattr(org, "legal_type", None),
            "industry": getattr(org, "industry", None),
            "timezone": getattr(org, "timezone", "UTC"),
            "subscription_tier": org.subscription_tier,
            "is_active": getattr(org, "is_active", True),
        }

    def _entity_dict(self, e: LegalEntityModel) -> dict:
        return {
            "id": e.id,
            "org_id": e.org_id,
            "name": e.name,
            "jurisdiction": e.jurisdiction,
            "base_currency": e.base_currency,
            "legal_form": getattr(e, "legal_form", None),
            "industry": getattr(e, "industry", None),
            "is_active": getattr(e, "is_active", True),
        }
