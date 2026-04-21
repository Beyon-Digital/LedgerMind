from __future__ import annotations

from pydantic import BaseModel, Field
from fastapi import APIRouter, Depends, HTTPException

from api.dependencies import get_container, require_role, get_current_actor
from application.common import ActorMetadata, Role
from application.services.auth_service import AuthService

router = APIRouter(prefix='/auth', tags=['auth'])


class RegisterRequest(BaseModel):
    organisation_name: str = Field(min_length=2)
    entity_name: str = Field(min_length=2)
    full_name: str = Field(min_length=2)
    email: str
    password: str = Field(min_length=8)
    country_code: str = 'US'
    base_currency: str = 'USD'


class LoginRequest(BaseModel):
    email: str
    password: str


class RefreshRequest(BaseModel):
    refresh_token: str


class InviteRequest(BaseModel):
    full_name: str
    email: str
    password: str = Field(min_length=8)
    roles: list[str] = Field(default_factory=lambda: [Role.TEAM_VIEWER])


@router.post('/register')
async def register(payload: RegisterRequest, container=Depends(get_container)):
    service = AuthService(container.db)
    try:
        return await service.register(**payload.model_dump())
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/login')
async def login(payload: LoginRequest, container=Depends(get_container)):
    service = AuthService(container.db)
    try:
        return await service.login(**payload.model_dump())
    except ValueError as exc:
        raise HTTPException(status_code=401, detail=str(exc)) from exc


@router.post('/refresh')
async def refresh(payload: RefreshRequest, container=Depends(get_container)):
    service = AuthService(container.db)
    try:
        return await service.refresh(payload.refresh_token)
    except ValueError as exc:
        raise HTTPException(status_code=401, detail=str(exc)) from exc


@router.post('/invite')
async def invite(payload: InviteRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = AuthService(container.db)
    return await service.invite(actor=actor, **payload.model_dump())


@router.get('/me')
async def me(actor: ActorMetadata = Depends(get_current_actor)):
    return {'user_id': actor.user_id, 'org_id': actor.org_id, 'entity_ids': actor.entity_ids, 'roles': actor.roles, 'email': actor.email}


# ─── OTP Auth ──────────────────────────────────────────────────────────────
import hashlib as _hashlib
import secrets
from uuid import uuid4

from sqlalchemy import select as _select

from application.security import hash_password
from application.services.otp_service import OtpService
from config.settings import settings
from infrastructure.database.models.auth_models import LegalEntityModel, OrganisationModel, UserModel
from infrastructure.database.models.otp_models import InvitationModel
from infrastructure.email.aws_ses_adapter import AwsSesAdapter
from infrastructure.email.stub_email_adapter import StubEmailAdapter
from infrastructure.sms.aws_sms_adapter import AwsSmsAdapter
from infrastructure.sms.stub_sms_adapter import StubSmsAdapter


def _get_sms():
    if settings.aws_access_key_id or settings.aws_sms_origination_number or settings.aws_sms_sender_id:
        return AwsSmsAdapter()
    return StubSmsAdapter()


def _get_email():
    if settings.aws_ses_from_email and (settings.aws_access_key_id or settings.aws_region):
        return AwsSesAdapter()
    return StubEmailAdapter()


def _hash_token(token: str) -> str:
    return _hashlib.sha256(token.encode()).hexdigest()


class OtpRequestPhone(BaseModel):
    phone: str
    purpose: str = 'login'
    locale: str = 'en'


class OtpVerifyPhone(BaseModel):
    phone: str
    otp: str
    purpose: str = 'login'
    org_name: str | None = None


class OtpRequestEmail(BaseModel):
    email: str
    purpose: str = 'login'
    locale: str = 'en'


class OtpVerifyEmail(BaseModel):
    email: str
    otp: str
    purpose: str = 'login'


@router.post('/otp/request')
async def otp_request_phone(payload: OtpRequestPhone, container=Depends(get_container)):
    svc = OtpService(container.db, _get_sms(), _get_email())
    await svc.request_otp(payload.phone, payload.purpose, payload.locale)
    return {'status': 'sent'}


@router.post('/otp/verify')
async def otp_verify_phone(payload: OtpVerifyPhone, container=Depends(get_container)):
    svc = OtpService(container.db, _get_sms(), _get_email())
    valid = await svc.verify_otp(payload.phone, payload.otp, payload.purpose)
    if not valid:
        raise HTTPException(status_code=401, detail='Invalid or expired OTP')
    async with container.db.session() as session:
        result = await session.execute(_select(UserModel).where(UserModel.phone == payload.phone))
        user = result.scalar_one_or_none()
        if not user:
            if not payload.org_name:
                raise HTTPException(status_code=400, detail='org_name required for first-time OTP signup')
            org = OrganisationModel(id=str(uuid4()), name=payload.org_name, country_code='US', tax_adapter='us_irs')
            entity = LegalEntityModel(id=str(uuid4()), org_id=org.id, name=payload.org_name, jurisdiction='US', base_currency='USD')
            user = UserModel(
                id=str(uuid4()),
                org_id=org.id,
                email=f'phone_{payload.phone.replace("+", "")}@ledgermind.app',
                full_name='',
                password_hash=hash_password(secrets.token_hex(16)),
                roles='org:admin,entity:controller,team:accountant,audit:reader',
                phone=payload.phone,
            )
            session.add_all([org, entity, user])
            await session.commit()
            org = await session.get(OrganisationModel, org.id)
            entities = [entity]
        else:
            org = await session.get(OrganisationModel, user.org_id)
            entities_result = await session.execute(_select(LegalEntityModel).where(LegalEntityModel.org_id == user.org_id))
            entities = list(entities_result.scalars().all())
    auth_service = AuthService(container.db)
    return await auth_service._build_auth_payload(user, org, entities)


@router.post('/otp/request-email')
async def otp_request_email(payload: OtpRequestEmail, container=Depends(get_container)):
    svc = OtpService(container.db, _get_sms(), _get_email())
    await svc.request_otp(payload.email.lower(), payload.purpose, payload.locale)
    return {'status': 'sent'}


@router.post('/otp/verify-email')
async def otp_verify_email(payload: OtpVerifyEmail, container=Depends(get_container)):
    svc = OtpService(container.db, _get_sms(), _get_email())
    valid = await svc.verify_otp(payload.email.lower(), payload.otp, payload.purpose)
    if not valid:
        raise HTTPException(status_code=401, detail='Invalid or expired OTP')
    async with container.db.session() as session:
        result = await session.execute(_select(UserModel).where(UserModel.email == payload.email.lower()))
        user = result.scalar_one_or_none()
        if not user:
            raise HTTPException(status_code=404, detail='User not found — please register first')
        org = await session.get(OrganisationModel, user.org_id)
        entities_result = await session.execute(_select(LegalEntityModel).where(LegalEntityModel.org_id == user.org_id))
        entities = list(entities_result.scalars().all())
    auth_service = AuthService(container.db)
    return await auth_service._build_auth_payload(user, org, entities)


# ─── Invite Accept ──────────────────────────────────────────────────────────
from infrastructure.database.models.membership_models import OrganisationMembershipModel


class InviteAcceptRequest(BaseModel):
    full_name: str | None = None
    password: str | None = None


class InviteOtpVerifyRequest(BaseModel):
    otp: str


@router.get('/invite/{token}')
async def get_invite(token: str, container=Depends(get_container)):
    from datetime import UTC, datetime
    async with container.db.session() as session:
        token_hash = _hash_token(token)
        result = await session.execute(
            _select(InvitationModel).where(
                InvitationModel.token_hash == token_hash,
                InvitationModel.accepted_at == None,
            )
        )
        invite = result.scalar_one_or_none()
        if not invite:
            raise HTTPException(status_code=404, detail='Invitation not found or already used')
        if invite.expires_at.replace(tzinfo=UTC) < datetime.now(UTC):
            raise HTTPException(status_code=410, detail='Invitation has expired')
        org = await session.get(OrganisationModel, invite.org_id)
        return {'org_id': invite.org_id, 'org_name': org.name if org else '', 'email': invite.email, 'phone': invite.phone, 'expires_at': invite.expires_at.isoformat()}


@router.post('/invite/{token}/request-otp')
async def invite_request_otp(token: str, container=Depends(get_container)):
    from datetime import UTC, datetime
    async with container.db.session() as session:
        token_hash = _hash_token(token)
        result = await session.execute(
            _select(InvitationModel).where(InvitationModel.token_hash == token_hash, InvitationModel.accepted_at == None)
        )
        invite = result.scalar_one_or_none()
        if not invite:
            raise HTTPException(status_code=404, detail='Invitation not found')
        target = invite.phone or invite.email
        if not target:
            raise HTTPException(status_code=400, detail='No contact on invite')
    svc = OtpService(container.db, _get_sms(), _get_email())
    await svc.request_otp(target, 'invite')
    return {'status': 'sent'}


@router.post('/invite/{token}/verify-otp')
async def invite_verify_otp(token: str, payload: InviteOtpVerifyRequest, container=Depends(get_container)):
    from datetime import UTC, datetime
    async with container.db.session() as session:
        token_hash = _hash_token(token)
        result = await session.execute(
            _select(InvitationModel).where(InvitationModel.token_hash == token_hash, InvitationModel.accepted_at == None)
        )
        invite = result.scalar_one_or_none()
        if not invite:
            raise HTTPException(status_code=404, detail='Invitation not found')
        target = invite.phone or invite.email
        svc = OtpService(container.db, _get_sms(), _get_email())
        valid = await svc.verify_otp(target, payload.otp, 'invite')
        if not valid:
            raise HTTPException(status_code=401, detail='Invalid OTP')
        invite.accepted_at = datetime.now(UTC)
        user_result = await session.execute(
            _select(UserModel).where((UserModel.email == (invite.email or '')) | (UserModel.phone == (invite.phone or '')))
        )
        user = user_result.scalar_one_or_none()
        if user:
            membership = OrganisationMembershipModel(
                id=str(uuid4()),
                user_id=user.id,
                org_id=invite.org_id,
                status='active',
                is_default=False,
                invited_by=invite.invited_by,
                accepted_at=datetime.now(UTC),
            )
            session.add(membership)
        await session.commit()
    return {'status': 'accepted'}
