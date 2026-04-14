from __future__ import annotations

from uuid import uuid4

from fastapi.testclient import TestClient

from main import app


def _register_user(client: TestClient) -> tuple[dict, dict[str, str], str]:
    email = f"tester-{uuid4()}@example.com"
    response = client.post(
        "/api/v1/auth/register",
        json={
            "organisation_name": "Test Org",
            "entity_name": "Test Entity",
            "full_name": "Test User",
            "email": email,
            "password": "supersecure",
            "country_code": "US",
            "base_currency": "USD",
        },
    )
    assert response.status_code == 200
    payload = response.json()
    token = payload["access_token"]
    entity_id = payload["organisation"]["entities"][0]["id"]
    return payload, {"Authorization": f"Bearer {token}"}, entity_id


def test_register_login_refresh_round_trip() -> None:
    with TestClient(app) as client:
        payload, _, _ = _register_user(client)

        login = client.post("/api/v1/auth/login", json={"email": payload["user"]["email"], "password": "supersecure"})
        assert login.status_code == 200
        refresh = client.post("/api/v1/auth/refresh", json={"refresh_token": login.json()["refresh_token"]})
        assert refresh.status_code == 200
        assert refresh.json()["user"]["email"] == payload["user"]["email"]


def test_auth_ledger_and_audit_flow() -> None:
    with TestClient(app) as client:
        _, headers, entity_id = _register_user(client)

        cash = client.post("/api/v1/ledger/accounts", headers=headers, json={"entity_id": entity_id, "code": "1000", "name": "Cash", "type": "ASSET", "parent_code": None})
        revenue = client.post("/api/v1/ledger/accounts", headers=headers, json={"entity_id": entity_id, "code": "4000", "name": "Revenue", "type": "REVENUE", "parent_code": None})
        assert cash.status_code == 200
        assert revenue.status_code == 200

        entry = client.post("/api/v1/ledger/entries", headers=headers, json={
            "entity_id": entity_id,
            "entry_date": "2026-04-13",
            "description": "Consulting income",
            "debit_account": "1000",
            "credit_account": "4000",
            "amount": "1250.00",
            "currency": "USD",
        })
        assert entry.status_code == 200
        assert entry.json()["status"] == "DRAFT"

        trial_balance = client.get(f"/api/v1/ledger/trial-balance?entity_id={entity_id}", headers=headers)
        assert trial_balance.status_code == 200
        rows = trial_balance.json()
        assert len(rows) == 2
        assert rows[0]["accountCode"] == "1000"

        audit = client.get("/api/v1/audit", headers=headers)
        assert audit.status_code == 200
        assert len(audit.json()) >= 3
