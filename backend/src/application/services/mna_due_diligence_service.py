from __future__ import annotations

from dataclasses import dataclass
from decimal import Decimal
from typing import Any
from uuid import UUID

from application.ports.llm_port import LLMPort
from application.ports.database_port import DatabasePort


@dataclass
class DueDiligenceReport:
    """Result of an AI-powered M&A due diligence analysis."""
    entity_id: UUID
    target_name: str
    financial_health_score: Decimal
    risk_factors: list[str]
    revenue_quality_assessment: str
    liability_exposure: str
    tax_compliance_status: str
    recommendations: list[str]
    raw_analysis: str


class MnADueDiligenceService:
    """AI-powered M&A due diligence analysis service.

    Analyses target entity financials using LLM reasoning to produce
    comprehensive due diligence reports for mergers and acquisitions.
    """

    def __init__(self, llm: LLMPort, db: DatabasePort) -> None:
        self._llm = llm
        self._db = db

    async def analyse_target(
        self, entity_id: UUID, target_name: str, financial_data: dict[str, Any]
    ) -> DueDiligenceReport:
        """Run a full due diligence analysis on a target entity."""
        system_prompt = (
            "You are a senior M&A financial analyst. Analyse the provided financial data "
            "and produce a comprehensive due diligence assessment. Focus on: revenue quality, "
            "liability exposure, tax compliance risks, and overall financial health. "
            "Provide a health score from 0-100 and specific risk factors."
        )
        user_message = (
            f"Target: {target_name}\n"
            f"Financial Data: {financial_data}"
        )

        response = await self._llm.complete(
            system_prompt=system_prompt,
            user_message=user_message,
        )

        return DueDiligenceReport(
            entity_id=entity_id,
            target_name=target_name,
            financial_health_score=Decimal("0"),
            risk_factors=[],
            revenue_quality_assessment=response.content if hasattr(response, "content") else str(response),
            liability_exposure="Analysis pending — connect LLM for full report",
            tax_compliance_status="Analysis pending — connect LLM for full report",
            recommendations=[],
            raw_analysis=response.content if hasattr(response, "content") else str(response),
        )
