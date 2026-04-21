from __future__ import annotations

from datetime import UTC, datetime
from uuid import uuid4

from sqlalchemy import select

from application.common import ActorMetadata, Role
from application.feature_flags import flags_as_dict, get_flags_for_tier
from application.security import create_access_token, create_refresh_token, decode_token, hash_password, verify_password
from infrastructure.database.models.auth_models import LegalEntityModel, OrganisationModel, UserModel


class AuthService:
    def __init__(self, db) -> None:
        self._db = db

    async def register(self, *, organisation_name: str, entity_name: str, full_name: str, email: str, password: str, country_code: str, base_currency: str) -> dict:
        async with self._db.session() as session:
            existing = await session.execute(select(UserModel).where(UserModel.email == email.lower()))
            if existing.scalar_one_or_none() is not None:
                raise ValueError('Email already registered')

            org = OrganisationModel(
                id=str(uuid4()),
                name=organisation_name,
                country_code=country_code,
                tax_adapter='australia_ato' if country_code == 'AU' else 'us_irs',
            )
            entity = LegalEntityModel(
                id=str(uuid4()),
                org_id=org.id,
                name=entity_name,
                jurisdiction=country_code,
                base_currency=base_currency,
            )
            user = UserModel(
                id=str(uuid4()),
                org_id=org.id,
                email=email.lower(),
                full_name=full_name,
                password_hash=hash_password(password),
                roles=','.join([Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.AUDIT_READER]),
            )
            session.add_all([org, entity, user])
            await session.commit()
            return await self._build_auth_payload(user, org, [entity])

    async def login(self, *, email: str, password: str) -> dict:
        async with self._db.session() as session:
            result = await session.execute(select(UserModel).where(UserModel.email == email.lower()))
            user = result.scalar_one_or_none()
            if user is None or not verify_password(password, user.password_hash):
                raise ValueError('Invalid email or password')
            org = await session.get(OrganisationModel, user.org_id)
            entities = (await session.execute(select(LegalEntityModel).where(LegalEntityModel.org_id == user.org_id))).scalars().all()
            user.last_login = datetime.now(UTC)
            await session.commit()
            return await self._build_auth_payload(user, org, list(entities))

    async def invite(self, *, actor: ActorMetadata, full_name: str, email: str, password: str, roles: list[str]) -> dict:
        async with self._db.session() as session:
            user = UserModel(
                id=str(uuid4()),
                org_id=actor.org_id,
                email=email.lower(),
                full_name=full_name,
                password_hash=hash_password(password),
                roles=','.join(roles),
            )
            session.add(user)
            await session.commit()
            return {'id': user.id, 'email': user.email, 'full_name': user.full_name, 'roles': roles}

    async def refresh(self, refresh_token: str) -> dict:
        payload = decode_token(refresh_token, expected_type='refresh')
        async with self._db.session() as session:
            user = await session.get(UserModel, payload['sub'])
            if user is None:
                raise ValueError('Unknown user')
            org = await session.get(OrganisationModel, user.org_id)
            entities = (await session.execute(select(LegalEntityModel).where(LegalEntityModel.org_id == user.org_id))).scalars().all()
            return await self._build_auth_payload(user, org, list(entities))

    async def _build_auth_payload(self, user: UserModel, org: OrganisationModel, entities: list[LegalEntityModel]) -> dict:
        actor = ActorMetadata(
            user_id=user.id,
            org_id=org.id,
            entity_ids=[entity.id for entity in entities],
            roles=[role for role in user.roles.split(',') if role],
            email=user.email,
        )
        return {
            'access_token': create_access_token(actor),
            'refresh_token': create_refresh_token(user.id, org.id),
            'user': {
                'id': user.id,
                'email': user.email,
                'name': user.full_name,
                'role': actor.roles[0] if actor.roles else Role.TEAM_VIEWER,
                'orgId': org.id,
            },
            'organisation': {
                'id': org.id,
                'name': org.name,
                'subscription_tier': org.subscription_tier,
                'feature_flags': flags_as_dict(get_flags_for_tier(org.subscription_tier)),
                'entities': [
                    {
                        'id': entity.id,
                        'name': entity.name,
                        'jurisdiction': entity.jurisdiction,
                        'baseCurrency': entity.base_currency,
                    }
                    for entity in entities
                ],
            },
        }
