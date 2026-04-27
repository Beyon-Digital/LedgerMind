from __future__ import annotations

from datetime import date
from decimal import Decimal
from uuid import UUID

from fastapi import APIRouter, Depends, HTTPException, Query
from pydantic import BaseModel, Field

from api.dependencies import ensure_entity_access, get_container, require_role
from application.common import ActorMetadata, Role
from application.commands.ledger_commands import CreateAccountHandler, CreateJournalEntryHandler, PostJournalEntryHandler, VoidJournalEntryHandler
from application.queries.ledger_queries import GetTrialBalanceQueryHandler, ListAccountsQueryHandler, ListJournalEntriesQueryHandler
from domain.ledger.commands import CreateJournalEntry, JournalEntryLine

router = APIRouter(prefix='/ledger', tags=['ledger'])


class CreateAccountRequest(BaseModel):
    entity_id: str
    code: str
    name: str
    type: str
    parent_code: str | None = None


class CreateEntryRequest(BaseModel):
    entity_id: str
    entry_date: date
    description: str
    lines: list['CreateEntryLineRequest']
    currency: str = 'USD'
    reference: str | None = None


class CreateEntryLineRequest(BaseModel):
    account_id: str | None = None
    account_code: str
    debit: Decimal = Field(default=Decimal('0'), ge=0)
    credit: Decimal = Field(default=Decimal('0'), ge=0)
    memo: str | None = None
    tax_metadata: dict[str, str | int | float | bool | None] | None = None


class VoidEntryRequest(BaseModel):
    reason: str = Field(min_length=3)


@router.get('/accounts')
async def list_accounts(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await ListAccountsQueryHandler(container.db).handle(actor.org_id, entity_id)


@router.post('/accounts')
async def create_account(payload: CreateAccountRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    ensure_entity_access(payload.entity_id, actor)
    code = await CreateAccountHandler(container.event_store).handle(
        entity_id=payload.entity_id,
        code=payload.code,
        name=payload.name,
        account_type=payload.type,
        parent_code=payload.parent_code,
        actor_id=actor.user_id,
    )
    return {'code': code}


@router.get('/entries')
async def list_entries(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await ListJournalEntriesQueryHandler(container.db).handle(actor.org_id, entity_id)


@router.post('/entries')
async def create_entry(payload: CreateEntryRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    ensure_entity_access(payload.entity_id, actor)
    command = CreateJournalEntry(
        entry_date=payload.entry_date,
        description=payload.description,
        lines=[
            JournalEntryLine(
                account_id=UUID(line.account_id) if line.account_id else None,
                account_code=line.account_code,
                debit=line.debit,
                credit=line.credit,
                memo=line.memo,
                tax_metadata=line.tax_metadata,
            )
            for line in payload.lines
        ],
        currency=payload.currency,
        created_by=UUID(actor.user_id),
        entity_id=UUID(payload.entity_id),
        reference=payload.reference,
    )
    entry_id = await CreateJournalEntryHandler(container.event_store).handle(command)
    entries = await ListJournalEntriesQueryHandler(container.db).handle(actor.org_id, payload.entity_id)
    created = next(entry for entry in entries if entry['id'] == entry_id)
    return created


@router.post('/entries/{entry_id}/post')
async def post_entry(entry_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        await PostJournalEntryHandler(container.event_store).handle(entry_id, actor.user_id)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    return {'id': entry_id, 'status': 'POSTED'}


@router.post('/entries/{entry_id}/void')
async def void_entry(entry_id: str, payload: VoidEntryRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        await VoidJournalEntryHandler(container.event_store).handle(entry_id, actor.user_id, payload.reason)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
    return {'id': entry_id, 'status': 'VOIDED'}


@router.get('/trial-balance')
async def trial_balance(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await GetTrialBalanceQueryHandler(container.db).handle(actor.org_id, entity_id)
