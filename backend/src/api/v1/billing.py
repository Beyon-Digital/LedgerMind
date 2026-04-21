from __future__ import annotations

import json

from fastapi import APIRouter, Depends, Header, HTTPException, Request
from pydantic import BaseModel
from sqlalchemy import select

from api.dependencies import get_container, get_current_actor, require_role
from application.common import ActorMetadata, Role
from application.services.subscription_service import SubscriptionService
from application.services.token_usage_service import TokenUsageService
from config.settings import settings
from infrastructure.database.models.auth_models import OrganisationModel
from infrastructure.payments.razorpay_adapter import RazorpayAdapter
from infrastructure.payments.stub_payment_adapter import StubPaymentAdapter

router = APIRouter(prefix='/billing', tags=['billing'])


def _get_gateway():
    if settings.razorpay_key_id:
        return RazorpayAdapter()
    return StubPaymentAdapter()


@router.get('/plans')
async def list_plans(container=Depends(get_container)):
    service = SubscriptionService(container.db, _get_gateway())
    return await service.list_plans()


@router.get('/subscription')
async def get_subscription(
    actor: ActorMetadata = Depends(get_current_actor),
    container=Depends(get_container),
):
    service = SubscriptionService(container.db, _get_gateway())
    result = await service.get_subscription(actor.org_id)
    return result or {}


class CheckoutRequest(BaseModel):
    plan_id: str
    billing_interval: str = 'monthly'


@router.post('/subscription/checkout')
async def checkout(
    payload: CheckoutRequest,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)),
    container=Depends(get_container),
):
    service = SubscriptionService(container.db, _get_gateway())
    try:
        return await service.initiate_checkout(actor.org_id, payload.plan_id, payload.billing_interval)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/subscription/cancel')
async def cancel_subscription(
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)),
    container=Depends(get_container),
):
    service = SubscriptionService(container.db, _get_gateway())
    try:
        return await service.cancel_subscription(actor.org_id, at_period_end=True)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


class OneTimeOrderRequest(BaseModel):
    plan_id: str


@router.post('/orders/one-time')
async def one_time_order(
    payload: OneTimeOrderRequest,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)),
    container=Depends(get_container),
):
    service = SubscriptionService(container.db, _get_gateway())
    try:
        return await service.initiate_checkout(actor.org_id, payload.plan_id, 'one_time')
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.get('/invoices')
async def list_invoices(
    actor: ActorMetadata = Depends(get_current_actor),
    container=Depends(get_container),
):
    service = SubscriptionService(container.db, _get_gateway())
    return await service.list_invoices(actor.org_id)


@router.get('/usage')
async def get_usage(
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)),
    container=Depends(get_container),
):
    async with container.db.session() as session:
        org = await session.get(OrganisationModel, actor.org_id)
        tier = (org.subscription_tier if org else 'starter') or 'starter'
    service = TokenUsageService(container.db)
    return await service.get_usage_summary(actor.org_id, tier)


@router.post('/webhooks/razorpay')
async def razorpay_webhook(
    request: Request,
    x_razorpay_signature: str | None = Header(default=None),
    container=Depends(get_container),
):
    body = await request.body()
    gw = _get_gateway()
    # Verify signature if we have a real Razorpay secret
    if settings.razorpay_webhook_secret and x_razorpay_signature:
        if not gw.verify_webhook_signature(body, x_razorpay_signature, settings.razorpay_webhook_secret):
            raise HTTPException(status_code=400, detail='Invalid webhook signature')
    try:
        event = json.loads(body)
    except Exception as exc:
        raise HTTPException(status_code=400, detail='Invalid JSON') from exc

    event_id = event.get('id', '')
    event_type = event.get('event', '')
    payload = event.get('payload', {})
    org_id = None

    # Extract org info from subscription payload
    sub_entity = payload.get('subscription', {}).get('entity', {})
    if sub_entity:
        notes = sub_entity.get('notes', {})
        org_id = notes.get('org_id')

    service = SubscriptionService(container.db, gw)
    result = await service.handle_webhook(event_id, event_type, event, org_id)
    return result
