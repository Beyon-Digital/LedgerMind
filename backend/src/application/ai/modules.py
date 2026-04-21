"""DSPy pipeline modules for LedgerMind AI Copilot."""
from __future__ import annotations

import json

from application.ai.signatures import DSPY_AVAILABLE

if DSPY_AVAILABLE:
    import dspy
    from application.ai.signatures import (
        AnomalyDetection,
        CopilotChatResponse,
        FinancialContextSummary,
        PolicyGuardrail,
        SuggestionGeneration,
        TaxFilingPreparation,
        TransactionCategorisation,
        UserIntentClassification,
    )

    class CopilotChatPipeline(dspy.Module):
        def __init__(self) -> None:
            super().__init__()
            self.summarize = dspy.Predict(FinancialContextSummary)
            self.classify = dspy.Predict(UserIntentClassification)
            self.suggest = dspy.Predict(SuggestionGeneration)
            self.guardrail = dspy.Predict(PolicyGuardrail)
            self.respond = dspy.Predict(CopilotChatResponse)

        def forward(self, entity_metrics: str, user_message: str):
            summary = self.summarize(entity_metrics=entity_metrics)
            intent = self.classify(user_message=user_message, financial_context=summary.summary)
            suggestions = self.suggest(entity_context=entity_metrics, intent_type=intent.intent_type)
            guardrail = self.guardrail(intent_type=intent.intent_type, suggested_action=suggestions.suggestions_json[:200])
            response = self.respond(
                financial_context=summary.summary,
                user_message=user_message,
                suggestions_summary=suggestions.suggestions_json[:300],
            )
            return dspy.Prediction(
                summary=summary.summary,
                intent_type=intent.intent_type,
                is_critical=intent.is_critical.lower().strip() == 'true',
                suggestions_json=suggestions.suggestions_json,
                safe=guardrail.safe.lower().strip() == 'true',
                blocked_reason=guardrail.blocked_reason,
                reply_text=response.reply_text,
            )

    class TransactionCategorizerPipeline(dspy.Module):
        def __init__(self) -> None:
            super().__init__()
            self.categorise = dspy.Predict(TransactionCategorisation)
            self.guardrail = dspy.Predict(PolicyGuardrail)

        def forward(self, transaction_description: str, entity_context: str):
            cat = self.categorise(
                transaction_description=transaction_description,
                entity_context=entity_context,
            )
            guard = self.guardrail(
                intent_type='categorise',
                suggested_action=f"Set category '{cat.category}' on transaction",
            )
            confidence = 0.0
            try:
                confidence = float(cat.confidence)
            except (ValueError, TypeError):
                pass
            return dspy.Prediction(
                category=cat.category,
                suggested_account_code=cat.suggested_account_code,
                confidence=confidence,
                rationale=cat.rationale,
                safe=guard.safe.lower().strip() == 'true',
                requires_approval=confidence < 0.7,
            )

    class TaxFilingPipeline(dspy.Module):
        def __init__(self) -> None:
            super().__init__()
            self.prepare = dspy.Predict(TaxFilingPreparation)
            self.guardrail = dspy.Predict(PolicyGuardrail)

        def forward(self, period_start: str, period_end: str, entity_financials: str, jurisdiction: str):
            prep = self.prepare(
                period_start=period_start,
                period_end=period_end,
                entity_financials=entity_financials,
                jurisdiction=jurisdiction,
            )
            # Tax filings always require human review — enforce via guardrail
            guard = self.guardrail(
                intent_type='tax',
                suggested_action=f"Submit tax filing for {jurisdiction} period {period_start} to {period_end}",
            )
            return dspy.Prediction(
                filing_data_json=prep.filing_data_json,
                human_review_required=True,
                safe=guard.safe.lower().strip() == 'true',
                blocked_reason=guard.blocked_reason,
            )

    class AnomalyDetectionPipeline(dspy.Module):
        def __init__(self, severity_threshold: str = 'high') -> None:
            super().__init__()
            self.detect = dspy.Predict(AnomalyDetection)
            self.severity_threshold = severity_threshold

        def forward(self, transactions_json: str):
            result = self.detect(transactions_json=transactions_json)
            anomalies = []
            try:
                parsed = json.loads(result.anomalies_json)
                severity_order = {'low': 0, 'medium': 1, 'high': 2}
                threshold = severity_order.get(self.severity_threshold, 2)
                anomalies = [a for a in parsed if severity_order.get(a.get('severity', 'low'), 0) >= threshold]
            except (json.JSONDecodeError, TypeError):
                pass
            return dspy.Prediction(anomalies=anomalies)
