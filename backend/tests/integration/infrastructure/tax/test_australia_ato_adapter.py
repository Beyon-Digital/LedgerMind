from __future__ import annotations

import pytest
from datetime import date
from decimal import Decimal
from uuid import uuid4, UUID

from domain.ledger.value_objects import EntityId, FiscalPeriod
from infrastructure.tax.australia_ato_adapter import AustraliaATOAdapter


@pytest.fixture()
def adapter() -> AustraliaATOAdapter:
    return AustraliaATOAdapter()


@pytest.fixture()
def quarterly_period() -> FiscalPeriod:
    return FiscalPeriod(start=date(2025, 1, 1), end=date(2025, 3, 31))


@pytest.fixture()
def entity() -> EntityId:
    return EntityId(value=uuid4())


# ---------------------------------------------------------------------------
# BAS calculation
# ---------------------------------------------------------------------------


def test_bas_quarterly_filer_fields(
    adapter: AustraliaATOAdapter, quarterly_period: FiscalPeriod
) -> None:
    result = adapter.calculate_bas(
        sales=Decimal("100000"),
        gst_free_sales=Decimal("10000"),
        purchases=Decimal("50000"),
        salary=Decimal("30000"),
        withholding=Decimal("6000"),
        annual_turnover=Decimal("400000"),
        period=quarterly_period,
    )

    assert result["G1_total_sales"] == Decimal("100000")
    # GST on sales = (100000 - 10000) * 10% = 9000
    assert result["1A_gst_on_sales"] == Decimal("9000.00")
    # GST on purchases = 50000 * 10% = 5000
    assert result["1B_gst_on_purchases"] == Decimal("5000.00")
    assert result["net_gst_payable"] == Decimal("4000.00")
    assert result["W1_total_salary_wages"] == Decimal("30000")
    assert result["W2_withheld_from_salary"] == Decimal("6000")
    assert result["lodgement_cycle"] == "quarterly"


def test_bas_monthly_filer_for_large_turnover(
    adapter: AustraliaATOAdapter, quarterly_period: FiscalPeriod
) -> None:
    result = adapter.calculate_bas(
        sales=Decimal("5000000"),
        gst_free_sales=Decimal("0"),
        purchases=Decimal("2000000"),
        salary=Decimal("1000000"),
        withholding=Decimal("300000"),
        annual_turnover=Decimal("25_000_000"),
        period=quarterly_period,
    )
    assert result["lodgement_cycle"] == "monthly"


def test_bas_annual_filer_below_threshold(
    adapter: AustraliaATOAdapter, quarterly_period: FiscalPeriod
) -> None:
    result = adapter.calculate_bas(
        sales=Decimal("50000"),
        gst_free_sales=Decimal("0"),
        purchases=Decimal("20000"),
        salary=Decimal("0"),
        withholding=Decimal("0"),
        annual_turnover=Decimal("50000"),
        period=quarterly_period,
    )
    assert result["lodgement_cycle"] == "annual"


# ---------------------------------------------------------------------------
# STP Phase 2 payload
# ---------------------------------------------------------------------------


def test_stp_payload_has_required_fields(adapter: AustraliaATOAdapter) -> None:
    record = adapter.build_stp_employee_record(
        employee_id="EMP001",
        gross_income=Decimal("5000.00"),
        tax_withheld=Decimal("1000.00"),
        super_amount=Decimal("575.00"),
    )
    assert "employee_id" in record
    assert "gross_income" in record
    assert "tax_withheld" in record
    assert "super_amount" in record


def test_stp_payload_values(adapter: AustraliaATOAdapter) -> None:
    record = adapter.build_stp_employee_record(
        employee_id="EMP002",
        gross_income=Decimal("9091.00"),
        tax_withheld=Decimal("2000.00"),
        super_amount=Decimal("920.00"),
    )
    assert record["employee_id"] == "EMP002"
    assert record["gross_income"] == Decimal("9091.00")
    assert record["tax_withheld"] == Decimal("2000.00")
    assert record["super_amount"] == Decimal("920.00")


@pytest.mark.asyncio
async def test_generate_report_contains_bas_and_stp(
    adapter: AustraliaATOAdapter, quarterly_period: FiscalPeriod, entity: EntityId
) -> None:
    report = await adapter.generate_report(quarterly_period, entity)
    assert "bas" in report
    assert "stp" in report
    assert report["stp"]["submission_type"] == "STP_PHASE_2"


# ---------------------------------------------------------------------------
# Superannuation calculation
# ---------------------------------------------------------------------------


def test_super_calculation_at_11_5_percent(adapter: AustraliaATOAdapter) -> None:
    result = adapter.calculate_super(Decimal("5000.00"))
    assert result == Decimal("575.00")


def test_super_calculation_zero_wages(adapter: AustraliaATOAdapter) -> None:
    assert adapter.calculate_super(Decimal("0")) == Decimal("0.00")


def test_super_auto_calculated_in_stp_if_not_provided(
    adapter: AustraliaATOAdapter,
) -> None:
    record = adapter.build_stp_employee_record(
        employee_id="EMP003",
        gross_income=Decimal("10000.00"),
        tax_withheld=Decimal("2500.00"),
    )
    # 10000 * 11.5% = 1150
    assert record["super_amount"] == Decimal("1150.00")


# ---------------------------------------------------------------------------
# GST-free categories
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_basic_food_is_gst_free(adapter: AustraliaATOAdapter) -> None:
    result = await adapter.calculate_tax({"amount": "100.00", "category": "basic_food"})
    assert result["gst"] == Decimal("0")
    assert result["gst_free"] is True


@pytest.mark.asyncio
async def test_medical_is_gst_free(adapter: AustraliaATOAdapter) -> None:
    result = await adapter.calculate_tax({"amount": "200.00", "category": "medical"})
    assert result["gst"] == Decimal("0")
    assert result["gst_free"] is True


@pytest.mark.asyncio
async def test_education_is_gst_free(adapter: AustraliaATOAdapter) -> None:
    result = await adapter.calculate_tax({"amount": "300.00", "category": "education"})
    assert result["gst_free"] is True


@pytest.mark.asyncio
async def test_exports_are_gst_free(adapter: AustraliaATOAdapter) -> None:
    result = await adapter.calculate_tax({"amount": "500.00", "category": "exports"})
    assert result["gst_free"] is True


@pytest.mark.asyncio
async def test_standard_item_attracts_gst(adapter: AustraliaATOAdapter) -> None:
    result = await adapter.calculate_tax(
        {"amount": "110.00", "category": "electronics"}
    )
    assert result["gst_free"] is False
    # GST portion of a GST-inclusive price: 110 * 10/110 = 10.00
    assert result["gst"] == Decimal("10.00")


# ---------------------------------------------------------------------------
# Quarterly super due dates
# ---------------------------------------------------------------------------


def test_quarterly_super_due_dates_returns_four_quarters(
    adapter: AustraliaATOAdapter,
) -> None:
    dates = adapter.get_quarterly_super_due_dates(2024)
    assert len(dates) == 4
    quarters = [d["quarter"] for d in dates]
    assert "Q1 (Jul-Sep)" in quarters
    assert "Q4 (Apr-Jun)" in quarters
