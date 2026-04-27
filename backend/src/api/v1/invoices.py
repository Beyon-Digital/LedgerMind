from __future__ import annotations

from datetime import date
from decimal import Decimal

from fastapi import APIRouter, Depends, HTTPException, Query
from pydantic import BaseModel, Field

from api.dependencies import ensure_entity_access, get_container, require_role
from application.common import ActorMetadata, Role
from application.services.invoice_service import InvoiceService

router = APIRouter(prefix='/invoices', tags=['invoices'])


class InvoiceLineItemRequest(BaseModel):
    description: str
    quantity: float = Field(gt=0)
    unit_price: Decimal = Field(gt=0)
    tax_rate: Decimal = Field(default=Decimal('0'))


class CreateInvoiceRequest(BaseModel):
    entity_id: str
    counterparty: str
    issue_date: date
    due_date: date
    line_items: list[InvoiceLineItemRequest]
    currency: str = 'USD'
    notes: str | None = None


class RecordPaymentRequest(BaseModel):
    amount: Decimal = Field(gt=0)


@router.get('/')
async def list_invoices(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await InvoiceService(container.db).list_invoices(actor.org_id, entity_id)


@router.post('/')
async def create_invoice(payload: CreateInvoiceRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    ensure_entity_access(payload.entity_id, actor)
    try:
        return await InvoiceService(container.db).create_invoice(org_id=actor.org_id, **payload.model_dump())
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/{invoice_id}/send')
async def send_invoice(invoice_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        return await InvoiceService(container.db).send_invoice(actor.org_id, invoice_id)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/{invoice_id}/payments')
async def record_payment(invoice_id: str, payload: RecordPaymentRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        return await InvoiceService(container.db).record_payment(actor.org_id, invoice_id, payload.amount)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/{invoice_id}/write-off')
async def write_off_invoice(invoice_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        return await InvoiceService(container.db).write_off(actor.org_id, invoice_id)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.get('/aging')
async def aging_summary(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await InvoiceService(container.db).aging_summary(actor.org_id, entity_id)
