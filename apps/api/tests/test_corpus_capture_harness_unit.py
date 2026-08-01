"""Unit and property coverage for the Legacy golden-corpus capture harness."""

from __future__ import annotations

import json

import pytest

from finops_api.corpus.capture import (
    FULL_SCOPE_OPERATIONS,
    capture_grounding_golden,
    capture_money_golden,
    operation_cases,
)
from finops_api.corpus.fixtures import FIXTURE_NAMES


def test_capture_plan_covers_every_frozen_graphql_operation() -> None:
    cases = operation_cases()
    captured = {case.operation for case in cases}

    assert set(FULL_SCOPE_OPERATIONS) <= captured
    assert len({case.entry_id for case in cases}) == len(cases)
    assert all(case.fixture in FIXTURE_NAMES for case in cases)


def test_every_copilot_entry_records_its_exact_scripted_mapping() -> None:
    copilot_cases = [case for case in operation_cases() if case.operation.startswith("copilot")]

    assert copilot_cases
    assert all(case.scripted is not None for case in copilot_cases)
    assert any(case.scripted for case in copilot_cases)
    assert any(case.scripted == {} for case in copilot_cases)


def test_money_golden_includes_zero_both_signs_and_numeric_extremes() -> None:
    golden = capture_money_golden()
    by_input = {case["input"]: case["output"] for case in golden["cases"]}

    assert by_input["0"] == "0.0000"
    assert by_input["-318204.1000"] == "-318204.1000"
    assert by_input["1200"] == "1200.0000"
    assert by_input["-999999999999999999999999.9999"].startswith("-")
    assert by_input["999999999999999999999999.9999"] == "999999999999999999999999.9999"


def test_grounding_golden_captures_null_fallback_and_cap_exceedance() -> None:
    fixtures = {fixture["name"]: fixture for fixture in capture_grounding_golden()["fixtures"]}

    nulls = fixtures["null_amount_fallback"]
    assert nulls["null_amount_fallback"] == "0.0000"
    assert "debit=0.0000 credit=0.0000" in nulls["render"]

    capped = fixtures["cap_exceeded"]
    assert capped["source_counts"] == {
        "accounts": 3,
        "ledger_entries": 3,
        "recent_events": 3,
    }
    assert capped["rendered_counts"] == capped["caps"]
    assert "ACCOUNTS (2):" in capped["render"]
    assert "Account 2" not in capped["render"]


@pytest.mark.parametrize("case", operation_cases(), ids=lambda case: case.entry_id)
def test_operation_case_is_json_round_trip_replayable(case) -> None:  # noqa: ANN001
    """Every generated plan selection survives JSON transport without losing replay data."""

    encoded = json.dumps(
        {
            "operation": case.operation,
            "fixture": case.fixture,
            "document": case.document,
            "variables": case.variables,
            "auth_profile": case.auth_profile,
            "scripted": case.scripted,
        },
        sort_keys=True,
    )
    restored = json.loads(encoded)

    assert restored["operation"] == case.operation
    assert restored["fixture"] in FIXTURE_NAMES
    assert restored["document"]
    assert restored["variables"] == case.variables
    if case.operation.startswith("copilot"):
        assert restored["scripted"] is not None
