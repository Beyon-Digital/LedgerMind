from __future__ import annotations

from datetime import date
from decimal import Decimal

from application.ports.tax_compliance_port import TaxCompliancePort
from domain.ledger.value_objects import EntityId, FiscalPeriod

from .base_tax_adapter import BaseTaxAdapter

GST_FREE_CATEGORIES: frozenset[str] = frozenset(
    {"basic_food", "medical", "education", "exports"}
)
GST_RATE = Decimal("0.10")
SUPER_GUARANTEE_RATE_2024_25 = Decimal("0.115")
MONTHLY_TURNOVER_THRESHOLD = Decimal("20_000_000")
ANNUAL_TURNOVER_THRESHOLD = Decimal("75_000")


class AustraliaATOAdapter(BaseTaxAdapter, TaxCompliancePort):
    """Australian Taxation Office adapter implementing GST, BAS, STP and Super."""

    def jurisdiction(self) -> str:
        return "AU"

    # ------------------------------------------------------------------
    # TaxCompliancePort implementation
    # ------------------------------------------------------------------

    async def calculate_tax(self, transaction: dict) -> dict:
        amount = Decimal(str(transaction.get("amount", "0")))
        category = str(transaction.get("category", ""))

        if category in GST_FREE_CATEGORIES:
            return {
                "gst": Decimal("0"),
                "category": category,
                "gst_free": True,
                "gst_inclusive_amount": amount,
                "gst_exclusive_amount": amount,
            }

        gst = (amount * GST_RATE / (1 + GST_RATE)).quantize(Decimal("0.01"))
        gst_exclusive = (amount / (1 + GST_RATE)).quantize(Decimal("0.01"))
        return {
            "gst": gst,
            "category": category,
            "gst_free": False,
            "gst_inclusive_amount": amount,
            "gst_exclusive_amount": gst_exclusive,
        }

    async def generate_report(self, period: FiscalPeriod, entity: EntityId) -> dict:
        bas = self._build_bas_structure(period, entity)
        stp = self._build_stp_payload(period, entity)
        return {"bas": bas, "stp": stp}

    async def validate_filing(self, report: dict) -> dict:
        required = {"G1_total_sales", "1A_gst_on_sales", "1B_gst_on_purchases"}
        errors = [f"Missing required field: {f}" for f in required if f not in report]
        return {"valid": len(errors) == 0, "errors": errors}

    async def get_deadlines(self, entity: EntityId, year: int) -> list[dict]:
        return [
            {
                "type": "BAS",
                "period": "Q1 (Jul-Sep)",
                "due_date": date(year, 10, 28).isoformat(),
                "jurisdiction": "AU",
            },
            {
                "type": "BAS",
                "period": "Q2 (Oct-Dec)",
                "due_date": date(year + 1, 1, 28).isoformat(),
                "jurisdiction": "AU",
            },
            {
                "type": "BAS",
                "period": "Q3 (Jan-Mar)",
                "due_date": date(year + 1, 4, 28).isoformat(),
                "jurisdiction": "AU",
            },
            {
                "type": "BAS",
                "period": "Q4 (Apr-Jun)",
                "due_date": date(year + 1, 7, 28).isoformat(),
                "jurisdiction": "AU",
            },
        ]

    # ------------------------------------------------------------------
    # Business Activity Statement (BAS)
    # ------------------------------------------------------------------

    def determine_lodgement_cycle(self, annual_turnover: Decimal) -> str:
        """Return lodgement cycle based on annual turnover."""
        if annual_turnover >= MONTHLY_TURNOVER_THRESHOLD:
            return "monthly"
        if annual_turnover < ANNUAL_TURNOVER_THRESHOLD:
            return "annual"
        return "quarterly"

    def calculate_bas(
        self,
        sales: Decimal,
        gst_free_sales: Decimal,
        purchases: Decimal,
        salary: Decimal,
        withholding: Decimal,
        annual_turnover: Decimal,
        period: FiscalPeriod,
    ) -> dict:
        """Calculate BAS fields G1, 1A, 1B, W1, W2."""
        taxable_sales = sales - gst_free_sales
        gst_on_sales = (taxable_sales * GST_RATE).quantize(Decimal("0.01"))
        gst_on_purchases = (purchases * GST_RATE).quantize(Decimal("0.01"))
        net_gst = gst_on_sales - gst_on_purchases

        return {
            "G1_total_sales": sales,
            "G1_gst_free_sales": gst_free_sales,
            "1A_gst_on_sales": gst_on_sales,
            "1B_gst_on_purchases": gst_on_purchases,
            "net_gst_payable": net_gst,
            "W1_total_salary_wages": salary,
            "W2_withheld_from_salary": withholding,
            "lodgement_cycle": self.determine_lodgement_cycle(annual_turnover),
            "period_start": period.start.isoformat(),
            "period_end": period.end.isoformat(),
        }

    # ------------------------------------------------------------------
    # Superannuation Guarantee
    # ------------------------------------------------------------------

    def calculate_super(self, gross_wages: Decimal) -> Decimal:
        """Calculate Superannuation Guarantee at 11.5% (2024/25 rate)."""
        return (gross_wages * SUPER_GUARANTEE_RATE_2024_25).quantize(Decimal("0.01"))

    def get_quarterly_super_due_dates(self, financial_year_start: int) -> list[dict]:
        """Return quarterly super payment due dates for a financial year starting July."""
        y = financial_year_start
        return [
            {"quarter": "Q1 (Jul-Sep)", "due_date": date(y, 10, 28).isoformat()},
            {"quarter": "Q2 (Oct-Dec)", "due_date": date(y + 1, 1, 28).isoformat()},
            {"quarter": "Q3 (Jan-Mar)", "due_date": date(y + 1, 4, 28).isoformat()},
            {"quarter": "Q4 (Apr-Jun)", "due_date": date(y + 1, 7, 28).isoformat()},
        ]

    # ------------------------------------------------------------------
    # Single Touch Payroll (STP) Phase 2
    # ------------------------------------------------------------------

    def build_stp_employee_record(
        self,
        employee_id: str,
        gross_income: Decimal,
        tax_withheld: Decimal,
        super_amount: Decimal | None = None,
    ) -> dict:
        """Build an STP Phase 2 employee record."""
        if super_amount is None:
            super_amount = self.calculate_super(gross_income)
        return {
            "employee_id": employee_id,
            "gross_income": gross_income,
            "tax_withheld": tax_withheld,
            "super_amount": super_amount,
        }

    # ------------------------------------------------------------------
    # Private helpers
    # ------------------------------------------------------------------

    def _build_bas_structure(self, period: FiscalPeriod, entity: EntityId) -> dict:
        return {
            "entity_id": str(entity.value),
            "period_start": period.start.isoformat(),
            "period_end": period.end.isoformat(),
            "G1_total_sales": Decimal("0"),
            "G1_gst_free_sales": Decimal("0"),
            "1A_gst_on_sales": Decimal("0"),
            "1B_gst_on_purchases": Decimal("0"),
            "net_gst_payable": Decimal("0"),
            "W1_total_salary_wages": Decimal("0"),
            "W2_withheld_from_salary": Decimal("0"),
            "lodgement_cycle": "quarterly",
        }

    def _build_stp_payload(self, period: FiscalPeriod, entity: EntityId) -> dict:
        return {
            "submission_type": "STP_PHASE_2",
            "entity_id": str(entity.value),
            "period_start": period.start.isoformat(),
            "period_end": period.end.isoformat(),
            "employees": [],
        }
