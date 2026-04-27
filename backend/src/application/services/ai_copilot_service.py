from __future__ import annotations

import json
import logging
import time
from datetime import UTC, datetime
from decimal import Decimal
from uuid import uuid4

from sqlalchemy import select

from application.ai.signatures import DSPY_AVAILABLE
from config.settings import settings
from infrastructure.database.models.copilot_models import (
    AITokenUsageModel,
    CopilotMessageModel,
    CopilotSuggestionModel,
)
from infrastructure.database.models.invoice_models import InvoiceModel
from infrastructure.database.models.inventory_models import InventoryItemModel
from infrastructure.database.models.payroll_models import PayrollRunModel
from infrastructure.database.models.reconciliation_models import BankTransactionModel

logger = logging.getLogger(__name__)


class AICopilotService:
    def __init__(self, db, llm, *, org_id: str = '', user_id: str = '') -> None:
        self._db = db
        self._llm = llm
        self._org_id = org_id
        self._user_id = user_id

    async def chat(self, *, org_id: str, entity_id: str, message: str) -> dict:
        context = await self._build_context(org_id, entity_id)
        start = time.monotonic()

        if settings.ai_feature_flag and settings.dspy_enabled and DSPY_AVAILABLE:
            reply_text, suggestions, is_critical = await self._chat_dspy(org_id, entity_id, message, context)
        else:
            reply_text, suggestions, is_critical = await self._chat_heuristic(org_id, entity_id, message, context)

        user_message = CopilotMessageModel(
            id=str(uuid4()), org_id=org_id, entity_id=entity_id, role='user', content=message
        )
        assistant_message = CopilotMessageModel(
            id=str(uuid4()), org_id=org_id, entity_id=entity_id, role='assistant', content=reply_text
        )
        async with self._db.session() as session:
            session.add_all([user_message, assistant_message])
            await session.commit()

        logger.info(
            'copilot_chat',
            extra={
                'org_id': self._org_id,
                'entity_id': entity_id,
                'user_id': self._user_id,
                'dspy_enabled': settings.dspy_enabled,
                'is_critical': is_critical,
                'latency_ms': int((time.monotonic() - start) * 1000),
            },
        )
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

    async def list_messages(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(
                select(CopilotMessageModel)
                .where(CopilotMessageModel.org_id == org_id, CopilotMessageModel.entity_id == entity_id)
                .order_by(CopilotMessageModel.created_at.asc())
            )).scalars().all()
            return [
                {'id': row.id, 'role': row.role, 'content': row.content, 'timestamp': row.created_at.isoformat(), 'suggestions': []}
                for row in rows
            ]

    async def list_suggestions(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(
                select(CopilotSuggestionModel)
                .where(CopilotSuggestionModel.org_id == org_id, CopilotSuggestionModel.entity_id == entity_id)
                .order_by(CopilotSuggestionModel.created_at.desc())
            )).scalars().all()
            return [self._serialize_suggestion(row) for row in rows]

    async def set_suggestion_status(self, org_id: str, suggestion_id: str, status: str) -> dict:
        async with self._db.session() as session:
            row = (await session.execute(select(CopilotSuggestionModel).where(CopilotSuggestionModel.id == suggestion_id, CopilotSuggestionModel.org_id == org_id))).scalar_one_or_none()
            if row is None:
                raise ValueError('Suggestion not found')
            row.status = status
            row.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(row)
            return self._serialize_suggestion(row)

    async def generate_transaction_suggestions(self, org_id: str, entity_id: str) -> dict:
        context = await self._build_context(org_id, entity_id)
        if settings.ai_feature_flag and settings.dspy_enabled and DSPY_AVAILABLE:
            suggestions = await self._generate_dspy_suggestions(org_id, entity_id, context)
        else:
            suggestions = await self._create_suggestions(
                org_id, entity_id, 'Categorise unmatched bank transactions', context, force_transaction_suggestions=True
            )
        return {'generated': len(suggestions), 'suggestions': suggestions}

    # ------------------------------------------------------------------
    # DSPy path
    # ------------------------------------------------------------------

    async def _chat_dspy(self, org_id: str, entity_id: str, message: str, context: dict) -> tuple[str, list[dict], bool]:
        from application.ai.modules import CopilotChatPipeline
        try:
            pipeline = CopilotChatPipeline()
            result = pipeline.forward(
                entity_metrics=json.dumps(context),
                user_message=message,
            )
            is_critical = result.is_critical
            safe = result.safe
            reply_text = result.reply_text or self._fallback_response(message, context)

            if not safe:
                logger.warning('guardrail_blocked', extra={'org_id': self._org_id, 'reason': result.blocked_reason})
                reply_text = 'I cannot assist with that action due to policy restrictions.'
                return reply_text, [], is_critical

            raw_suggestions = []
            try:
                raw_suggestions = json.loads(result.suggestions_json)
                if not isinstance(raw_suggestions, list):
                    raw_suggestions = []
            except (json.JSONDecodeError, TypeError):
                pass

            suggestions = await self._persist_dspy_suggestions(org_id, entity_id, raw_suggestions, is_critical, ai_generated=True)
            return reply_text, suggestions, is_critical
        except Exception as exc:
            logger.warning('dspy_pipeline_error', extra={'error': str(exc)})
            return await self._chat_heuristic(org_id, entity_id, message, context)

    async def _generate_dspy_suggestions(self, org_id: str, entity_id: str, context: dict) -> list[dict]:
        from application.ai.modules import TransactionCategorizerPipeline
        try:
            pipeline = TransactionCategorizerPipeline()
            entity_context_str = json.dumps(context)
            results = []
            for tx_desc in context.get('unmatchedTransactions', [])[:10]:
                pred = pipeline.forward(
                    transaction_description=tx_desc,
                    entity_context=entity_context_str,
                )
                results.append({
                    'type': 'categorise',
                    'description': f"Categorise: {tx_desc} → {pred.category}",
                    'recommended_action': 'review-unmatched-transactions',
                    'requires_approval': pred.requires_approval,
                    'rationale': pred.rationale,
                    'confidence': pred.confidence,
                })
            return await self._persist_dspy_suggestions(org_id, entity_id, results, False, ai_generated=True)
        except Exception as exc:
            logger.warning('dspy_categorise_error', extra={'error': str(exc)})
            return await self._create_suggestions(
                org_id, entity_id, 'Categorise unmatched bank transactions', context, force_transaction_suggestions=True
            )

    async def _persist_dspy_suggestions(
        self, org_id: str, entity_id: str, raw: list[dict], is_critical: bool, *, ai_generated: bool = True
    ) -> list[dict]:
        if not raw:
            return await self._create_suggestions(org_id, entity_id, '', await self._build_context(org_id, entity_id))
        models = []
        for item in raw:
            requires_approval = is_critical or item.get('requires_approval', True)
            models.append(CopilotSuggestionModel(
                id=str(uuid4()),
                org_id=org_id,
                entity_id=entity_id,
                type=item.get('type', 'review'),
                description=item.get('description', ''),
                payload_json={'entity_id': entity_id, 'recommendedAction': item.get('recommended_action', '')},
                status='pending',
                requires_approval=requires_approval,
                rationale=item.get('rationale'),
                ai_generated=ai_generated,
            ))
        async with self._db.session() as session:
            for model in models:
                existing = (await session.execute(
                    select(CopilotSuggestionModel).where(
                        CopilotSuggestionModel.org_id == model.org_id,
                        CopilotSuggestionModel.entity_id == model.entity_id,
                        CopilotSuggestionModel.description == model.description,
                        CopilotSuggestionModel.status == 'pending',
                    )
                )).scalar_one_or_none()
                if existing is None:
                    session.add(model)
            await session.commit()
            rows = (await session.execute(
                select(CopilotSuggestionModel)
                .where(CopilotSuggestionModel.org_id == org_id, CopilotSuggestionModel.entity_id == entity_id)
                .order_by(CopilotSuggestionModel.created_at.desc())
            )).scalars().all()
        return [self._serialize_suggestion(row) for row in rows[:5]]

    # ------------------------------------------------------------------
    # Heuristic path (existing behaviour)
    # ------------------------------------------------------------------

    async def _chat_heuristic(self, org_id: str, entity_id: str, message: str, context: dict) -> tuple[str, list[dict], bool]:
        system_prompt = (
            'You are LedgerMind, an accounting copilot. '
            'Provide concise operational guidance using the provided business context, '
            'and mention suggested follow-up actions.'
        )
        llm_response = await self._llm.complete(system_prompt, f'Context: {context}\nUser: {message}')
        reply_text = llm_response.get('text') or self._fallback_response(message, context)
        suggestions = await self._create_suggestions(org_id, entity_id, message, context)
        return reply_text, suggestions, False

    async def _build_context(self, org_id: str, entity_id: str) -> dict:
        async with self._db.session() as session:
            invoice_count = len((await session.execute(
                select(InvoiceModel).where(InvoiceModel.org_id == org_id, InvoiceModel.entity_id == entity_id)
            )).scalars().all())
            payroll_count = len((await session.execute(
                select(PayrollRunModel).where(PayrollRunModel.org_id == org_id, PayrollRunModel.entity_id == entity_id)
            )).scalars().all())
            inventory_count = len((await session.execute(
                select(InventoryItemModel).where(InventoryItemModel.org_id == org_id, InventoryItemModel.entity_id == entity_id)
            )).scalars().all())
            unmatched = [
                row for row in (await session.execute(
                    select(BankTransactionModel).where(BankTransactionModel.org_id == org_id, BankTransactionModel.entity_id == entity_id)
                )).scalars().all()
                if row.reconciliation_status == 'UNMATCHED'
            ]
        return {
            'invoiceCount': invoice_count,
            'payrollRunCount': payroll_count,
            'inventoryItemCount': inventory_count,
            'unmatchedTransactionCount': len(unmatched),
            'unmatchedTransactions': [row.description for row in unmatched[:5]],
        }

    async def _create_suggestions(
        self, org_id: str, entity_id: str, message: str, context: dict, force_transaction_suggestions: bool = False
    ) -> list[dict]:
        suggestions: list[CopilotSuggestionModel] = []
        lowered = message.lower()
        if force_transaction_suggestions or 'categor' in lowered or context['unmatchedTransactionCount']:
            suggestions.append(CopilotSuggestionModel(
                id=str(uuid4()),
                org_id=org_id,
                entity_id=entity_id,
                type='categorise',
                description=f"{max(context['unmatchedTransactionCount'], 1)} bank transactions need categorisation",
                payload_json={'entity_id': entity_id, 'recommendedAction': 'review-unmatched-transactions'},
                status='pending',
                requires_approval=True,
                ai_generated=False,
            ))
        if 'invoice' in lowered:
            suggestions.append(CopilotSuggestionModel(
                id=str(uuid4()),
                org_id=org_id,
                entity_id=entity_id,
                type='invoice-follow-up',
                description='Review open invoices and send reminders for overdue receivables',
                payload_json={'entity_id': entity_id, 'recommendedAction': 'open-invoices-aging'},
                status='pending',
                requires_approval=True,
                ai_generated=False,
            ))
        if 'payroll' in lowered or context['payrollRunCount']:
            suggestions.append(CopilotSuggestionModel(
                id=str(uuid4()),
                org_id=org_id,
                entity_id=entity_id,
                type='payroll-check',
                description='Validate the latest payroll run before approval and payment',
                payload_json={'entity_id': entity_id, 'recommendedAction': 'review-payroll-run'},
                status='pending',
                requires_approval=True,
                ai_generated=False,
            ))
        if not suggestions:
            suggestions.append(CopilotSuggestionModel(
                id=str(uuid4()),
                org_id=org_id,
                entity_id=entity_id,
                type='review',
                description='No urgent actions detected. Review dashboard metrics for changes.',
                payload_json={'entity_id': entity_id, 'recommendedAction': 'open-dashboard'},
                status='pending',
                requires_approval=False,
                ai_generated=False,
            ))
        async with self._db.session() as session:
            for suggestion in suggestions:
                existing = (await session.execute(
                    select(CopilotSuggestionModel).where(
                        CopilotSuggestionModel.org_id == suggestion.org_id,
                        CopilotSuggestionModel.entity_id == suggestion.entity_id,
                        CopilotSuggestionModel.description == suggestion.description,
                        CopilotSuggestionModel.status == 'pending',
                    )
                )).scalar_one_or_none()
                if existing is None:
                    session.add(suggestion)
            await session.commit()
            rows = (await session.execute(
                select(CopilotSuggestionModel)
                .where(CopilotSuggestionModel.org_id == org_id, CopilotSuggestionModel.entity_id == entity_id)
                .order_by(CopilotSuggestionModel.created_at.desc())
            )).scalars().all()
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
            'requires_approval': getattr(row, 'requires_approval', True),
            'rationale': getattr(row, 'rationale', None),
            'ai_generated': getattr(row, 'ai_generated', False),
        }
