from __future__ import annotations

from uuid import uuid4

from fastapi.testclient import TestClient

from main import app


def _register(client: TestClient) -> tuple[dict, dict[str, str], str]:
    email = f"runtime-{uuid4()}@example.com"
    response = client.post(
        "/api/v1/auth/register",
        json={
            "organisation_name": "Runtime Org",
            "entity_name": "Runtime Entity",
            "full_name": "Runtime User",
            "email": email,
            "password": "supersecure",
            "country_code": "US",
            "base_currency": "USD",
        },
    )
    assert response.status_code == 200
    payload = response.json()
    headers = {"Authorization": f"Bearer {payload['access_token']}"}
    entity_id = payload["organisation"]["entities"][0]["id"]
    return payload, headers, entity_id


def test_runtime_modules_end_to_end() -> None:
    with TestClient(app) as client:
        _, headers, entity_id = _register(client)

        invoice = client.post(
            "/api/v1/invoices/",
            headers=headers,
            json={
                "entity_id": entity_id,
                "counterparty": "Acme Corp",
                "issue_date": "2026-04-14",
                "due_date": "2026-04-30",
                "line_items": [
                    {"description": "Consulting", "quantity": 2, "unit_price": "500.00", "tax_rate": "0.10"}
                ],
                "currency": "USD",
            },
        )
        assert invoice.status_code == 200
        invoice_id = invoice.json()["id"]
        assert client.post(f"/api/v1/invoices/{invoice_id}/send", headers=headers).status_code == 200
        assert client.post(f"/api/v1/invoices/{invoice_id}/payments", headers=headers, json={"amount": "1100.00"}).status_code == 200
        aging = client.get(f"/api/v1/invoices/aging?entity_id={entity_id}", headers=headers)
        assert aging.status_code == 200

        payroll = client.post(
            "/api/v1/payroll/runs",
            headers=headers,
            json={
                "entity_id": entity_id,
                "period": "April 2026",
                "employee_count": 5,
                "gross_total": "10000.00",
                "tax_withheld": "2500.00",
                "currency": "USD",
            },
        )
        assert payroll.status_code == 200
        payroll_id = payroll.json()["id"]
        assert client.post(f"/api/v1/payroll/runs/{payroll_id}/process", headers=headers).status_code == 200
        assert client.post(f"/api/v1/payroll/runs/{payroll_id}/approve", headers=headers).status_code == 200
        assert client.post(f"/api/v1/payroll/runs/{payroll_id}/pay", headers=headers).status_code == 200

        inventory = client.post(
            "/api/v1/inventory/items",
            headers=headers,
            json={
                "entity_id": entity_id,
                "sku": "SKU-1",
                "name": "Widget",
                "quantity": 10,
                "unit_cost": "12.50",
                "currency": "USD",
            },
        )
        assert inventory.status_code == 200
        inventory_id = inventory.json()["id"]
        issued = client.post(f"/api/v1/inventory/items/{inventory_id}/issue", headers=headers, json={"quantity": 2})
        assert issued.status_code == 200
        assert issued.json()["quantity"] == 8

        connection = client.post("/api/v1/reconciliation/connections", headers=headers, json={"entity_id": entity_id, "provider": "plaid-sandbox"})
        assert connection.status_code == 200
        transactions = client.get(f"/api/v1/reconciliation/transactions?entity_id={entity_id}", headers=headers)
        assert transactions.status_code == 200
        transaction_id = transactions.json()[0]["id"]

        account_cash = client.post("/api/v1/ledger/accounts", headers=headers, json={"entity_id": entity_id, "code": "1000", "name": "Cash", "type": "ASSET", "parent_code": None})
        account_rev = client.post("/api/v1/ledger/accounts", headers=headers, json={"entity_id": entity_id, "code": "4000", "name": "Revenue", "type": "REVENUE", "parent_code": None})
        assert account_cash.status_code == 200 and account_rev.status_code == 200
        entry = client.post("/api/v1/ledger/entries", headers=headers, json={"entity_id": entity_id, "entry_date": "2026-04-14", "description": "Runtime test", "debit_account": "1000", "credit_account": "4000", "amount": "500.00", "currency": "USD"})
        assert entry.status_code == 200
        entry_id = entry.json()["id"]
        assert client.post(f"/api/v1/reconciliation/transactions/{transaction_id}/match", headers=headers, json={"journal_entry_id": entry_id, "category": "Revenue"}).status_code == 200
        assert client.post(f"/api/v1/reconciliation/transactions/{transaction_id}/reconcile", headers=headers).status_code == 200

        copilot = client.post("/api/v1/copilot/chat", headers=headers, json={"entity_id": entity_id, "message": "Help me categorise bank transactions and review invoices"})
        assert copilot.status_code == 200
        assert copilot.json()["message"]["role"] == "assistant"
        suggestions = client.get(f"/api/v1/copilot/suggestions?entity_id={entity_id}", headers=headers)
        assert suggestions.status_code == 200
        suggestion_id = suggestions.json()[0]["id"]
        assert client.post(f"/api/v1/copilot/suggestions/{suggestion_id}/approve", headers=headers).status_code == 200

        pipeline = client.post("/api/v1/pipelines/ai-suggestions", headers=headers, json={"entity_id": entity_id})
        assert pipeline.status_code == 200
        assert pipeline.json()["status"] in {"completed", "pending", "started", "success"}
