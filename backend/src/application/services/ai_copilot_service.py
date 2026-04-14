from __future__ import annotations

from datetime import UTC, datetime
from decimal import Decimal
from uuid import uuid4

from sqlalchemy import select

from infrastructure.database.models.copilot_models import CopilotMessageModel, CopilotSuggestionModel
from infrastructure.database.models.invoice_models import InvoiceModel
from infrastructure.database.models.inventory_models import InventoryItemModel
from infrastructure.database.models.payroll_models import PayrollRunModel
from infrastructure.database.models.reconciliation_models import BankTransactionModel


class AICopilotService:
    def __init__(self, db, llm) -> None:
        self._db = db
        self._llm = llm

    async def chat(self, *, entity_id: str, message: str) -> dict:
        context = await self._build_context(entity_id)
        system_prompt = (
            'You are LedgerMind, an accounting copilot. '
            'Provide concise operational guidance using the provided business context, '
            'and mention suggested follow-up actions.'
        )
        llm_response = await self._llm.complete(system_prompt, f'Context: {context}\\nUser: {message}')
        reply_text = llm_response.get('text') or self._fallback_response(message, context)
        suggestions = await self._create_suggestions(entity_id, message, context)
        user_message = CopilotMessageModel(id=str(uuid4()), entity_id=entity_id, role='user', content=message)
        assistant_message = CopilotMessageModel(id=str(uuid4()), entity_id=entity_id, role='assistant', content=reply_text)
        async with self._db.session() as session:
            session.add_all([user_message, assistant_message])
            await session.commit()
        return {
            'message': {
                'id': assistant_message.id,
                'role': 'assistant',
                'content': reply_text,
                'timestamp': assistant_message.created_at.isoformat() if assistant_message.created_at else datetime.now(UTC).isoformat(),
                'suggestions': suggestions,
            },
            'context': context,
        }

    async def list_messages(self, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(select(CopilotMessageModel).where(CopilotMessageModel.entity_id == entity_id).order_by(CopilotMessageModel.created_at.asc()))).scalars().all()
            return [
                {'id': row.id, 'role': row.role, 'content': row.content, 'timestamp': row.created_at.isoformat(), 'suggestions': []}
                for row in rows
            ]

    async def list_suggestions(self, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(select(CopilotSuggestionModel).where(CopilotSuggestionModel.entity_id == entity_id).order_by(CopilotSuggestionModel.created_at.desc()))).scalars().all()
            return [self._serialize_suggestion(row) for row in rows]

    async def set_suggestion_status(self, suggestion_id: str, status: str) -> dict:
        async with self._db.session() as session:
            row = await session.get(CopilotSuggestionModel, suggestion_id)
            if row is None:
                raise ValueError('Suggestion not found')
            row.status = status
            row.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(row)
            return self._serialize_suggestion(row)

    async def generate_transaction_suggestions(self, entity_id: str) -> dict:
        context = await self._build_context(entity_id)
        suggestions = await self._create_suggestions(entity_id, 'Categorise unmatched bank transactions', context, force_transaction_suggestions=True)
        return {'generated': len(suggestions), 'suggestions': suggestions}

    async def _build_context(self, entity_id: str) -> dict:
        async with self._db.session() as session:
            invoice_count = len((await session.execute(select(InvoiceModel).where(InvoiceModel.entity_id == entity_id))).scalars().all())
            payroll_count = len((await session.execute(select(PayrollRunModel).where(PayrollRunModel.entity_id == entity_id))).scalars().all())
            inventory_count = len((await session.execute(select(InventoryItemModel).where(InventoryItemModel.entity_id == entity_id))).scalars().all())
            unmatched = [row for row in (await session.execute(select(BankTransactionModel).where(BankTransactionModel.entity_id == entity_id))).scalars().all() if row.reconciliation_status == 'UNMATCHED']
        return {
            'invoiceCount': invoice_count,
            'payrollRunCount': payroll_count,
            'inventoryItemCount': inventory_count,
            'unmatchedTransactionCount': len(unmatched),
            'unmatchedTransactions': [row.description for row in unmatched[:5]],
        }

    async def _create_suggestions(self, entity_id: str, message: str, context: dict, force_transaction_suggestions: bool = False) -> list[dict]:
        suggestions: list[CopilotSuggestionModel] = []
        lowered = message.lower()
        if force_transaction_suggestions or 'categor' in lowered or context['unmatchedTransactionCount']:
            suggestions.append(CopilotSuggestionModel(
                id=str(uuid4()),
                entity_id=entity_id,
                type='categorise',
                description=f"{max(context['unmatchedTransactionCount'], 1)} bank transactions need categorisation",
                payload_json={'entity_id': entity_id, 'recommendedAction': 'review-unmatched-transactions'},
                status='pending',
            ))
        if 'invoice' in lowered:
            suggestions.append(CopilotSuggestionModel(
                id=str(uuid4()),
                entity_id=entity_id,
                type='invoice-follow-up',
                description='Review open invoices and send reminders for overdue receivables',
                payload_json={'entity_id': entity_id, 'recommendedAction': 'open-invoices-aging'},
                status='pending',
            ))
        if 'payroll' in lowered or context['payrollRunCount']:
            suggestions.append(CopilotSuggestionModel(
                id=str(uuid4()),
                entity_id=entity_id,
                type='payroll-check',
                description='Validate the latest payroll run before approval and payment',
                payload_json={'entity_id': entity_id, 'recommendedAction': 'review-payroll-run'},
                status='pending',
            ))
        if not suggestions:
            suggestions.append(CopilotSuggestionModel(
                id=str(uuid4()),
                entity_id=entity_id,
                type='review',
                description='No urgent actions detected. Review dashboard metrics for changes.',
                payload_json={'entity_id': entity_id, 'recommendedAction': 'open-dashboard'},
                status='pending',
            ))
        async with self._db.session() as session:
            for suggestion in suggestions:
                existing = (await session.execute(select(CopilotSuggestionModel).where(CopilotSuggestionModel.entity_id == suggestion.entity_id, CopilotSuggestionModel.description == suggestion.description, CopilotSuggestionModel.status == 'pending'))).scalar_one_or_none()
                if existing is None:
                    session.add(suggestion)
            await session.commit()
            rows = (await session.execute(select(CopilotSuggestionModel).where(CopilotSuggestionModel.entity_id == entity_id).order_by(CopilotSuggestionModel.created_at.desc()))).scalars().all()
        return [self._serialize_suggestion(row) for row in rows[:5]]

    def _fallback_response(self, message: str, context: dict) -> str:
        return (
            f"You asked: '{message}'. Current context: {context['invoiceCount']} invoices, "
            f"{context['payrollRunCount']} payroll runs, {context['inventoryItemCount']} inventory items, and "
            f"{context['unmatchedTransactionCount']} unmatched bank transactions. "
            "I generated the most relevant next-step suggestions for you to review."
        )

    def _serialize_suggestion(self, row: CopilotSuggestionModel) -> dict:
        return {
            'id': row.id,
            'type': row.type,
            'description': row.description,
            'payload': row.payload_json,
            'status': row.status,
        }
