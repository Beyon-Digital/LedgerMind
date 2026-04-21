"""DSPy signatures for LedgerMind AI Copilot."""
from __future__ import annotations

try:
    import dspy

    class FinancialContextSummary(dspy.Signature):
        """Summarise entity financial metrics in plain language."""
        entity_metrics: str = dspy.InputField(desc="JSON-encoded entity financial metrics")
        summary: str = dspy.OutputField(desc="Concise 2-3 sentence summary of key financial health indicators")

    class UserIntentClassification(dspy.Signature):
        """Classify the user's accounting-related message intent."""
        user_message: str = dspy.InputField(desc="The user's message")
        financial_context: str = dspy.InputField(desc="Brief financial context")
        intent_type: str = dspy.OutputField(desc="One of: categorise, invoice, payroll, reconcile, query, tax, general")
        is_critical: str = dspy.OutputField(desc="'true' if the action is irreversible or high-risk, else 'false'")

    class TransactionCategorisation(dspy.Signature):
        """Categorise a bank transaction and suggest an account code."""
        transaction_description: str = dspy.InputField(desc="Raw transaction description from the bank")
        entity_context: str = dspy.InputField(desc="Entity industry and account codes summary")
        category: str = dspy.OutputField(desc="Accounting category name")
        suggested_account_code: str = dspy.OutputField(desc="Suggested chart-of-accounts code")
        confidence: str = dspy.OutputField(desc="Confidence score between 0.0 and 1.0 as a string")
        rationale: str = dspy.OutputField(desc="One-sentence rationale")

    class SuggestionGeneration(dspy.Signature):
        """Generate structured action suggestions based on entity context and user intent."""
        entity_context: str = dspy.InputField(desc="JSON entity financial context")
        intent_type: str = dspy.InputField(desc="Classified intent type")
        suggestions_json: str = dspy.OutputField(
            desc='JSON array of suggestions. Each item: {"type": str, "description": str, "recommended_action": str, "requires_approval": bool}'
        )

    class CopilotChatResponse(dspy.Signature):
        """Generate a helpful copilot reply."""
        financial_context: str = dspy.InputField(desc="Entity financial context summary")
        user_message: str = dspy.InputField(desc="User's message")
        suggestions_summary: str = dspy.InputField(desc="Brief summary of generated suggestions")
        reply_text: str = dspy.OutputField(desc="Helpful, concise reply (2-4 sentences)")

    class TaxFilingPreparation(dspy.Signature):
        """Prepare a tax filing data structure from entity financials."""
        period_start: str = dspy.InputField(desc="Filing period start date ISO")
        period_end: str = dspy.InputField(desc="Filing period end date ISO")
        entity_financials: str = dspy.InputField(desc="JSON entity financial data relevant to tax")
        jurisdiction: str = dspy.InputField(desc="Tax jurisdiction code (AU/US/UK/EU/IN)")
        filing_data_json: str = dspy.OutputField(desc="JSON-encoded filing data structure for the jurisdiction")
        human_review_required: str = dspy.OutputField(desc="Always 'true' — tax filings always require human review")

    class AnomalyDetection(dspy.Signature):
        """Detect anomalies in a list of bank transactions."""
        transactions_json: str = dspy.InputField(desc="JSON array of recent bank transactions")
        anomalies_json: str = dspy.OutputField(
            desc='JSON array of anomalies. Each: {"transaction_id": str, "reason": str, "severity": "low"|"medium"|"high"}'
        )

    class PolicyGuardrail(dspy.Signature):
        """Check whether a proposed AI action is safe to proceed."""
        intent_type: str = dspy.InputField(desc="Classified intent type")
        suggested_action: str = dspy.InputField(desc="The proposed action description")
        safe: str = dspy.OutputField(desc="'true' if safe to proceed, 'false' if it should be blocked")
        blocked_reason: str = dspy.OutputField(desc="Reason for blocking, or empty string if safe")

    DSPY_AVAILABLE = True

except ImportError:
    DSPY_AVAILABLE = False
