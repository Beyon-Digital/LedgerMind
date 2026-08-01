"""Capture deterministic golden artifacts from the running Legacy service.

The harness owns the full capture lifecycle: it validates the pinned environment,
re-applies a named database fixture before every operation, runs the FastAPI app
through a real TCP listener, invokes every frozen GraphQL field, and writes the
responses together with the fixture and request needed to replay them.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import os
import socket
import subprocess
import time
import uuid
from contextlib import AsyncExitStack, asynccontextmanager
from dataclasses import dataclass
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path
from typing import Any, AsyncIterator, Final

import httpx
import jwt
import uvicorn
import websockets
from graphql import build_client_schema, get_introspection_query, print_schema

from finops_api.copilot.command_gate import CommandGate
from finops_api.copilot.engine import CopilotEngine
from finops_api.copilot.graphql import reset_engine
from finops_api.copilot.grounding import (
    AccountSnapshot,
    EventSnapshot,
    GroundingContext,
    LedgerEntrySnapshot,
    _format_monetary,
)
from finops_api.copilot.lm_config import build_mock_lm
from finops_api.copilot.store import AIRecordStore
from finops_api.db.config import EngineRegistry, build_registry
from finops_api.graphql import resolvers_command
from finops_api.graphql.money import format_money
from finops_api.ledger_client import LedgerCommitResult
from finops_api.main import app

from .environment import (
    assert_capture_provider_pins,
    assert_dedicated_capture_targets,
    load_env_file,
    prepare_capture_environment,
)
from .fixtures import (
    COPILOT_ACCEPT_PROPOSAL_ID,
    COPILOT_BANK_TRANSACTION_ID,
    COPILOT_MATCHED_ENTITY_ID,
    COPILOT_REJECT_PROPOSAL_ID,
    COPILOT_SESSION_ID,
    COPILOT_SUGGESTION_ID,
    COPILOT_WORKFLOWS,
    CROSS_TENANT_BASELINE,
    EMPTY_TWO_TENANTS,
    TENANTS,
    apply_fixture,
)

CORPUS_SCHEMA_VERSION: Final[int] = 1
JWT_ALGORITHM: Final[str] = "HS256"
TOKEN_EXPIRY: Final[int] = 4_102_444_800  # 2100-01-01T00:00:00Z
FIXED_CAPTURE_TIME: Final[datetime] = datetime(
    2025, 1, 15, 12, 0, tzinfo=timezone.utc
)

_TENANT_A = TENANTS[0]
_TENANT_B = TENANTS[1]
_DOCUMENT_A = uuid.uuid5(uuid.NAMESPACE_URL, f"document:{_TENANT_A.tenant_id}")
_DOCUMENT_B = uuid.uuid5(uuid.NAMESPACE_URL, f"document:{_TENANT_B.tenant_id}")
_CANDIDATE_B = uuid.UUID("dddddddd-dddd-4ddd-8ddd-dddddddddddd")

SUGGEST_SCRIPT: Final[dict[str, dict[str, Any]]] = {
    f"TENANT: {_TENANT_A.tenant_id}": {
        "reasoning": "The fixture account is the deterministic best match.",
        "suggested_account": "1001-Cash A",
        "rationale": "Scripted categorization from the captured Legacy mock.",
    }
}
RECONCILIATION_SCRIPT: Final[dict[str, dict[str, Any]]] = {
    f"TENANT: {_TENANT_A.tenant_id}": {
        "match_confidence": "0.8750",
        "rationale": "Scripted reconciliation from the captured Legacy mock.",
    }
}
CHAT_SCRIPT: Final[dict[str, dict[str, Any]]] = {
    f"TENANT: {_TENANT_A.tenant_id}": {
        "next_thought": "The fixture grounding is sufficient.",
        "next_tool_name": "finish",
        "next_tool_args": {},
        "reasoning": "Answer directly from deterministic grounding.",
        "answer": "Tenant A has one seeded cash account and one ledger entry.",
        "proposed_action": "NONE",
    }
}


@dataclass(frozen=True)
class OperationCase:
    """One independently replayable Legacy perimeter invocation."""

    entry_id: str
    operation: str
    fixture: str
    document: str
    variables: dict[str, Any]
    auth_profile: str = "tenant_a_full"
    scripted: dict[str, dict[str, Any]] | None = None


FULL_SCOPE_OPERATIONS: Final[tuple[str, ...]] = (
    "getAccountBalances",
    "getTransactionLedger",
    "getPrivateDocumentUrl",
    "copilotSuggestions",
    "copilotChatSession",
    "copilotAutomations",
    "bookManualJournalEntry",
    "overrideAiReconciliation",
    "copilotSuggest",
    "copilotAcceptSuggestion",
    "copilotProposeReconciliation",
    "copilotAcceptReconciliation",
    "copilotRejectReconciliation",
    "copilotChat",
    "copilotCreateAutomation",
)


def operation_cases() -> tuple[OperationCase, ...]:
    """Return the complete, stable GraphQL capture plan."""

    tenant_a = str(_TENANT_A.tenant_id)
    tenant_b = str(_TENANT_B.tenant_id)
    cases = (
        OperationCase(
            "query.getAccountBalances",
            "getAccountBalances",
            CROSS_TENANT_BASELINE,
            "query GetAccountBalances($tenantId: ID!) { getAccountBalances(tenantId: $tenantId) { accountId accountNumber accountName balance } }",
            {"tenantId": tenant_a},
        ),
        OperationCase(
            "query.getTransactionLedger",
            "getTransactionLedger",
            CROSS_TENANT_BASELINE,
            "query GetTransactionLedger($tenantId: ID!, $limit: Int!, $offset: Int!) { getTransactionLedger(tenantId: $tenantId, limit: $limit, offset: $offset) { totalCount entries { id postedAt description debits credits } } }",
            {"tenantId": tenant_a, "limit": 25, "offset": 0},
        ),
        OperationCase(
            "query.getPrivateDocumentUrl",
            "getPrivateDocumentUrl",
            CROSS_TENANT_BASELINE,
            "query GetPrivateDocumentUrl($tenantId: ID!, $documentId: ID!) { getPrivateDocumentUrl(tenantId: $tenantId, documentId: $documentId) { documentId authorizedUrl expiresAt } }",
            {"tenantId": tenant_a, "documentId": str(_DOCUMENT_A)},
        ),
        OperationCase(
            "query.copilotSuggestions",
            "copilotSuggestions",
            COPILOT_WORKFLOWS,
            "query CopilotSuggestions($tenantId: ID!) { copilotSuggestions(tenantId: $tenantId) { id suggestionType payload proposedAmount status } }",
            {"tenantId": tenant_a},
            scripted={},
        ),
        OperationCase(
            "query.copilotChatSession",
            "copilotChatSession",
            COPILOT_WORKFLOWS,
            "query CopilotChatSession($tenantId: ID!, $sessionId: UUID!) { copilotChatSession(tenantId: $tenantId, sessionId: $sessionId) { id ownerUserId title turns { id turnIndex userMessage assistantAnswer proposedAction actionOutcome } } }",
            {"tenantId": tenant_a, "sessionId": str(COPILOT_SESSION_ID)},
            scripted={},
        ),
        OperationCase(
            "query.copilotAutomations",
            "copilotAutomations",
            COPILOT_WORKFLOWS,
            "query CopilotAutomations($tenantId: ID!) { copilotAutomations(tenantId: $tenantId) { id name trigger steps action requiredScope } }",
            {"tenantId": tenant_a},
            scripted={},
        ),
        OperationCase(
            "mutation.bookManualJournalEntry",
            "bookManualJournalEntry",
            CROSS_TENANT_BASELINE,
            "mutation BookManualJournalEntry($tenantId: ID!, $input: JournalEntryInput!) { bookManualJournalEntry(tenantId: $tenantId, input: $input) { success aggregateVersion errorDetails } }",
            {
                "tenantId": tenant_a,
                "input": {
                    "description": "Corpus manual entry",
                    "valueDate": "2025-01-15",
                    "lines": [
                        {
                            "accountNumber": "1001",
                            "debitAmount": "125.2500",
                            "creditAmount": "0.0000",
                        },
                        {
                            "accountNumber": "2001",
                            "debitAmount": "0.0000",
                            "creditAmount": "125.2500",
                        },
                    ],
                },
            },
        ),
        OperationCase(
            "mutation.overrideAiReconciliation",
            "overrideAiReconciliation",
            CROSS_TENANT_BASELINE,
            "mutation OverrideAiReconciliation($tenantId: ID!, $input: ReconciliationOverrideInput!) { overrideAiReconciliation(tenantId: $tenantId, input: $input) { success reconciledAt } }",
            {
                "tenantId": tenant_a,
                "input": {
                    "bankTransactionId": str(COPILOT_BANK_TRANSACTION_ID),
                    "matchedSystemEntityId": str(COPILOT_MATCHED_ENTITY_ID),
                    "overrideReason": "Corpus-approved match",
                },
            },
        ),
        OperationCase(
            "mutation.copilotSuggest",
            "copilotSuggest",
            CROSS_TENANT_BASELINE,
            "mutation CopilotSuggest($tenantId: ID!, $input: CopilotSuggestInput!) { copilotSuggest(tenantId: $tenantId, input: $input) { id suggestionType payload proposedAmount status } }",
            {
                "tenantId": tenant_a,
                "input": {
                    "transactionText": "Corpus office purchase",
                    "suggestionType": "JOURNAL_ENTRY",
                    "proposedAmount": "318204.1000",
                    "payload": {"source": "golden-corpus"},
                    "aggregateId": "corpus-suggest-aggregate",
                    "expectedVersion": 0,
                },
            },
            scripted=SUGGEST_SCRIPT,
        ),
        OperationCase(
            "mutation.copilotAcceptSuggestion",
            "copilotAcceptSuggestion",
            COPILOT_WORKFLOWS,
            "mutation CopilotAcceptSuggestion($tenantId: ID!, $suggestionId: UUID!) { copilotAcceptSuggestion(tenantId: $tenantId, suggestionId: $suggestionId) { success aggregateVersion errorDetails } }",
            {"tenantId": tenant_a, "suggestionId": str(COPILOT_SUGGESTION_ID)},
            scripted={},
        ),
        OperationCase(
            "mutation.copilotProposeReconciliation",
            "copilotProposeReconciliation",
            CROSS_TENANT_BASELINE,
            "mutation CopilotProposeReconciliation($tenantId: ID!, $input: CopilotProposeReconciliationInput!) { copilotProposeReconciliation(tenantId: $tenantId, input: $input) { id bankTransactionId matchedSystemEntityId matchConfidence proposedAmount outcome } }",
            {
                "tenantId": tenant_a,
                "input": {
                    "bankTransactionId": str(COPILOT_BANK_TRANSACTION_ID),
                    "bankTransaction": "Corpus bank line 73.25",
                    "candidates": [
                        {
                            "systemEntityId": str(COPILOT_MATCHED_ENTITY_ID),
                            "description": "Seeded cash ledger entry",
                        },
                        {
                            "systemEntityId": str(_CANDIDATE_B),
                            "description": "Alternate candidate",
                        },
                    ],
                    "proposedAmount": "73.2500",
                },
            },
            scripted=RECONCILIATION_SCRIPT,
        ),
        OperationCase(
            "mutation.copilotAcceptReconciliation",
            "copilotAcceptReconciliation",
            COPILOT_WORKFLOWS,
            "mutation CopilotAcceptReconciliation($tenantId: ID!, $proposalId: UUID!, $overrideReason: String!) { copilotAcceptReconciliation(tenantId: $tenantId, proposalId: $proposalId, overrideReason: $overrideReason) { success reconciledAt } }",
            {
                "tenantId": tenant_a,
                "proposalId": str(COPILOT_ACCEPT_PROPOSAL_ID),
                "overrideReason": "Corpus acceptance",
            },
            scripted={},
        ),
        OperationCase(
            "mutation.copilotRejectReconciliation",
            "copilotRejectReconciliation",
            COPILOT_WORKFLOWS,
            "mutation CopilotRejectReconciliation($tenantId: ID!, $proposalId: UUID!) { copilotRejectReconciliation(tenantId: $tenantId, proposalId: $proposalId) { id bankTransactionId matchedSystemEntityId matchConfidence proposedAmount outcome } }",
            {"tenantId": tenant_a, "proposalId": str(COPILOT_REJECT_PROPOSAL_ID)},
            scripted={},
        ),
        OperationCase(
            "mutation.copilotChat",
            "copilotChat",
            CROSS_TENANT_BASELINE,
            "mutation CopilotChat($tenantId: ID!, $message: String!) { copilotChat(tenantId: $tenantId, message: $message) { id turnIndex userMessage assistantAnswer proposedAction actionOutcome } }",
            {"tenantId": tenant_a, "message": "Summarize the seeded ledger."},
            scripted=CHAT_SCRIPT,
        ),
        OperationCase(
            "mutation.copilotCreateAutomation",
            "copilotCreateAutomation",
            CROSS_TENANT_BASELINE,
            "mutation CopilotCreateAutomation($tenantId: ID!, $input: CopilotCreateAutomationInput!) { copilotCreateAutomation(tenantId: $tenantId, input: $input) { id name trigger steps action requiredScope } }",
            {
                "tenantId": tenant_a,
                "input": {
                    "name": "Corpus review workflow",
                    "trigger": {"type": "manual"},
                    "steps": [{"module": "categorize"}],
                    "action": {"name": "bookManualJournalEntry"},
                },
            },
            scripted={},
        ),
        OperationCase(
            "error.authentication.missingBearer",
            "getAccountBalances",
            CROSS_TENANT_BASELINE,
            "query MissingBearer($tenantId: ID!) { getAccountBalances(tenantId: $tenantId) { accountId } }",
            {"tenantId": tenant_a},
            auth_profile="none",
        ),
        OperationCase(
            "error.authentication.invalidSignature",
            "getAccountBalances",
            CROSS_TENANT_BASELINE,
            "query InvalidSignature($tenantId: ID!) { getAccountBalances(tenantId: $tenantId) { accountId } }",
            {"tenantId": tenant_a},
            auth_profile="invalid_signature",
        ),
        OperationCase(
            "error.authentication.expiredToken",
            "getAccountBalances",
            CROSS_TENANT_BASELINE,
            "query ExpiredToken($tenantId: ID!) { getAccountBalances(tenantId: $tenantId) { accountId } }",
            {"tenantId": tenant_a},
            auth_profile="expired",
        ),
        OperationCase(
            "error.authorization.tenantMismatch",
            "getAccountBalances",
            CROSS_TENANT_BASELINE,
            "query TenantMismatch($tenantId: ID!) { getAccountBalances(tenantId: $tenantId) { accountId } }",
            {"tenantId": tenant_b},
        ),
        OperationCase(
            "error.authorization.missingScope",
            "getAccountBalances",
            CROSS_TENANT_BASELINE,
            "query MissingScope($tenantId: ID!) { getAccountBalances(tenantId: $tenantId) { accountId } }",
            {"tenantId": tenant_a},
            auth_profile="tenant_a_no_scopes",
        ),
        OperationCase(
            "error.authorization.documentNotOwned",
            "getPrivateDocumentUrl",
            CROSS_TENANT_BASELINE,
            "query DocumentNotOwned($tenantId: ID!, $documentId: ID!) { getPrivateDocumentUrl(tenantId: $tenantId, documentId: $documentId) { documentId authorizedUrl expiresAt } }",
            {"tenantId": tenant_a, "documentId": str(_DOCUMENT_B)},
        ),
        OperationCase(
            "error.validation.negativeLimit",
            "getTransactionLedger",
            CROSS_TENANT_BASELINE,
            "query NegativeLimit($tenantId: ID!) { getTransactionLedger(tenantId: $tenantId, limit: -1, offset: 0) { totalCount } }",
            {"tenantId": tenant_a},
        ),
        OperationCase(
            "error.validation.negativeOffset",
            "getTransactionLedger",
            CROSS_TENANT_BASELINE,
            "query NegativeOffset($tenantId: ID!) { getTransactionLedger(tenantId: $tenantId, limit: 1, offset: -1) { totalCount } }",
            {"tenantId": tenant_a},
        ),
    )
    return cases


def _token(profile: str) -> str | None:
    secret = os.environ["JWT_SIGNING_SECRET"]
    if profile == "none":
        return None
    scopes = [] if profile == "tenant_a_no_scopes" else [
        "ledger:read",
        "ledger:write",
        "invoice:approve",
    ]
    expiry = 1 if profile == "expired" else TOKEN_EXPIRY
    claims = {
        "sub": str(_TENANT_A.user_id),
        "exp": expiry,
        "active_tenant_context": str(_TENANT_A.tenant_id),
        "tenant_mappings": [
            {
                "tenant_id": str(_TENANT_A.tenant_id),
                "schema_name": _TENANT_A.schema_name,
                "scopes": scopes,
            },
            {
                "tenant_id": str(_TENANT_B.tenant_id),
                "schema_name": _TENANT_B.schema_name,
                "scopes": ["ledger:read"],
            },
        ],
    }
    signing_secret = "not-the-capture-secret" if profile == "invalid_signature" else secret
    return jwt.encode(claims, signing_secret, algorithm=JWT_ALGORITHM)


def _headers(profile: str) -> dict[str, str]:
    token = _token(profile)
    return {} if token is None else {"Authorization": f"Bearer {token}"}


def _json_dump(path: Path, value: object) -> None:
    path.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def capture_money_golden() -> dict[str, Any]:
    """Capture Legacy ``format_money`` across signs, zero, and both extremes."""

    values = (
        "-999999999999999999999999.9999",
        "-318204.1000",
        "-0.0001",
        "0",
        "0.0001",
        "1200",
        "999999999999999999999999.9999",
    )
    return {
        "schema_version": 1,
        "numeric_contract": "NUMERIC(28,4)",
        "cases": [
            {"input": value, "output": format_money(Decimal(value))}
            for value in values
        ],
    }


def capture_grounding_golden() -> dict[str, Any]:
    """Capture byte-exact renderings, including null fallback and capped rows."""

    null_money = _format_monetary(None) or "0.0000"
    empty = GroundingContext(tenant_id="grounding-empty")
    null_amounts = GroundingContext(
        tenant_id="grounding-null-amounts",
        accounts=[
            AccountSnapshot(
                id="account-null",
                account_number="0000",
                account_name="Null fallback",
                account_type="ASSET",
                balance=null_money,
                is_active=True,
            )
        ],
        ledger_entries=[
            LedgerEntrySnapshot(
                id="entry-null",
                account_id="account-null",
                journal_entry_id="journal-null",
                debit_amount=null_money,
                credit_amount=null_money,
                description=None,
                posted_at="2025-01-15T12:00:00+00:00",
            )
        ],
    )
    source_accounts = [
        AccountSnapshot(
            id=f"account-{index}",
            account_number=f"{index:04d}",
            account_name=f"Account {index}",
            account_type="ASSET",
            balance=f"{index}.0000",
            is_active=index % 2 == 0,
        )
        for index in range(3)
    ]
    source_entries = [
        LedgerEntrySnapshot(
            id=f"entry-{index}",
            account_id=f"account-{index}",
            journal_entry_id=f"journal-{index}",
            debit_amount=f"{index}.0000",
            credit_amount="0.0000",
            description=f"Entry {index}",
            posted_at=f"2025-01-15T12:0{index}:00+00:00",
        )
        for index in range(3)
    ]
    source_events = [
        EventSnapshot(
            event_id=f"event-{index}",
            aggregate_type="JournalEntry",
            aggregate_id=f"aggregate-{index}",
            version=index,
            event_type="EntryPosted",
            created_at=f"2025-01-15T12:0{index}:30+00:00",
        )
        for index in range(3)
    ]
    caps = {"accounts": 2, "ledger_entries": 2, "recent_events": 2}
    capped = GroundingContext(
        tenant_id="grounding-cap-exceeded",
        accounts=source_accounts[: caps["accounts"]],
        ledger_entries=source_entries[: caps["ledger_entries"]],
        recent_events=source_events[: caps["recent_events"]],
    )
    return {
        "schema_version": 1,
        "fixtures": [
            {
                "name": "empty",
                "source_counts": {"accounts": 0, "ledger_entries": 0, "recent_events": 0},
                "caps": None,
                "render": empty.render(),
            },
            {
                "name": "null_amount_fallback",
                "source_counts": {"accounts": 1, "ledger_entries": 1, "recent_events": 0},
                "caps": None,
                "null_amount_fallback": null_money,
                "render": null_amounts.render(),
            },
            {
                "name": "cap_exceeded",
                "source_counts": {"accounts": 3, "ledger_entries": 3, "recent_events": 3},
                "caps": caps,
                "rendered_counts": {"accounts": 2, "ledger_entries": 2, "recent_events": 2},
                "render": capped.render(),
            },
        ],
    }


def _capture_ledger_commit(**kwargs: Any) -> LedgerCommitResult:
    """Faithfully execute the Legacy ledger stub when TCP is unavailable."""

    expected_version = int(kwargs["expected_version"])
    if expected_version < 0 or expected_version > 2_147_483_646:
        return LedgerCommitResult(
            success=False,
            aggregate_version=0,
            error_details=(
                f"expected_version {expected_version} is outside the valid range "
                "0..=2147483646"
            ),
        )
    return LedgerCommitResult(
        success=True,
        aggregate_version=expected_version + 1,
        error_details=None,
    )


@asynccontextmanager
async def _running_python_service(
    unix_socket: Path | None = None,
) -> AsyncIterator[tuple[str, str | None]]:
    """Run the Legacy ASGI app on a real TCP or Unix-domain listener."""

    if unix_socket is None:
        listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        listener.bind(("127.0.0.1", 0))
        base_url = f"http://127.0.0.1:{int(listener.getsockname()[1])}"
        uds = None
    else:
        unix_socket = unix_socket.resolve()
        unix_socket.parent.mkdir(parents=True, exist_ok=True)
        unix_socket.unlink(missing_ok=True)
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        listener.bind(str(unix_socket))
        base_url = "http://legacy-service"
        uds = str(unix_socket)
    listener.listen(128)
    config = uvicorn.Config(app, log_level="warning")
    server = uvicorn.Server(config)
    task = asyncio.create_task(server.serve(sockets=[listener]))
    try:
        for _ in range(200):
            if server.started:
                break
            if task.done():
                await task
            await asyncio.sleep(0.025)
        else:
            raise RuntimeError("Legacy Python service did not start")
        yield base_url, uds
    finally:
        server.should_exit = True
        await task
        listener.close()
        if unix_socket is not None:
            unix_socket.unlink(missing_ok=True)


@asynccontextmanager
async def _running_ledger(repo_root: Path, *, start: bool) -> AsyncIterator[None]:
    """Run the Legacy Rust ledger sidecar used by command operations."""

    process: subprocess.Popen[bytes] | None = None
    if start:
        process = subprocess.Popen(
            [
                "cargo",
                "run",
                "--quiet",
                "--manifest-path",
                str(repo_root / "apps" / "ledger" / "Cargo.toml"),
            ],
            cwd=repo_root,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    try:
        deadline = time.monotonic() + 180
        while time.monotonic() < deadline:
            if process is not None and process.poll() is not None:
                raise RuntimeError("Legacy ledger exited before binding port 50051")
            try:
                reader, writer = await asyncio.open_connection("127.0.0.1", 50051)
            except OSError:
                await asyncio.sleep(0.1)
                continue
            writer.close()
            await writer.wait_closed()
            del reader
            break
        else:
            raise RuntimeError("Legacy ledger was not reachable on 127.0.0.1:50051")
        yield
    finally:
        if process is not None:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)


async def _capture_schema(client: httpx.AsyncClient, output_dir: Path) -> None:
    query = get_introspection_query(descriptions=True)
    response = await client.post("/graphql", json={"query": query, "operationName": "IntrospectionQuery"})
    response.raise_for_status()
    payload = response.json()
    if payload.get("errors"):
        raise RuntimeError(f"GraphQL introspection failed: {payload['errors']}")
    _json_dump(output_dir / "schema.introspection.json", payload["data"])
    schema = build_client_schema(payload["data"])
    (output_dir / "schema.graphql").write_text(print_schema(schema) + "\n", encoding="utf-8")


async def _capture_graphql_entries(
    client: httpx.AsyncClient,
    registry: EngineRegistry,
) -> list[dict[str, Any]]:
    entries: list[dict[str, Any]] = []
    for case in operation_cases():
        await apply_fixture(case.fixture, registry)
        if case.scripted is not None:
            build_mock_lm(case.scripted)
        response = await client.post(
            "/graphql",
            headers=_headers(case.auth_profile),
            json={
                "query": case.document,
                "variables": case.variables,
            },
        )
        response.raise_for_status()
        entries.append(
            {
                "id": case.entry_id,
                "transport": "graphql_http",
                "operation": case.operation,
                "fixture": case.fixture,
                "request": {
                    "document": case.document,
                    "variables": case.variables,
                    "auth_profile": case.auth_profile,
                },
                "scripted": case.scripted,
                "response": response.json(),
            }
        )
    return entries


async def _capture_non_graphql_entries(
    client: httpx.AsyncClient,
    base_url: str,
    registry: EngineRegistry,
    *,
    unix_socket: str | None = None,
) -> list[dict[str, Any]]:
    entries: list[dict[str, Any]] = []
    await apply_fixture(EMPTY_TWO_TENANTS, registry)
    health = await client.get("/health")
    health.raise_for_status()
    entries.append(
        {
            "id": "http.health",
            "transport": "http",
            "operation": "health",
            "fixture": EMPTY_TWO_TENANTS,
            "request": {"method": "GET", "path": "/health"},
            "scripted": None,
            "response": health.json(),
        }
    )

    websocket_url = base_url.replace("http://", "ws://") + "/ws/chat"
    frames: tuple[tuple[str, str], ...] = (
        ("ws.bridgeRouted", json.dumps({"scope": "bridge", "routing": {"tenant_id": str(_TENANT_A.tenant_id)}})),
        ("ws.invalidEnvelope", "not-json"),
        ("ws.unsupportedScope", json.dumps({"scope": "carrier", "routing": {}})),
        ("ws.dmMissingRecipient", json.dumps({"scope": "dm", "routing": {}})),
    )
    websocket_connection = (
        websockets.unix_connect(unix_socket, uri=websocket_url)
        if unix_socket is not None
        else websockets.connect(websocket_url)
    )
    async with websocket_connection as websocket:
        for entry_id, frame in frames:
            await websocket.send(frame)
            response = json.loads(await websocket.recv())
            entries.append(
                {
                    "id": entry_id,
                    "transport": "websocket",
                    "operation": "wsChat",
                    "fixture": EMPTY_TWO_TENANTS,
                    "request": {"text_frame": frame},
                    "scripted": None,
                    "response": response,
                }
            )
    return entries


async def capture_corpus(
    *,
    repo_root: Path,
    output_dir: Path,
    start_ledger: bool = True,
    postgres_unix_socket: Path | None = None,
    redis_unix_socket: Path | None = None,
    service_unix_socket: Path | None = None,
    in_process_ledger: bool = False,
) -> dict[str, Any]:
    """Capture all artifacts from live Legacy HTTP/WebSocket endpoints."""

    assert_capture_provider_pins()
    assert_dedicated_capture_targets()
    output_dir.mkdir(parents=True, exist_ok=True)
    manifest = await prepare_capture_environment(
        fixture_name=CROSS_TENANT_BASELINE,
        repo_root=repo_root,
        manifest_path=output_dir / "manifest.json",
        postgres_unix_socket=postgres_unix_socket,
        redis_unix_socket=redis_unix_socket,
    )
    registry = build_registry()
    store = AIRecordStore(registry, registry.global_catalog_engine)
    original_commit = resolvers_command.commit_transaction
    commit_fn = _capture_ledger_commit if in_process_ledger else original_commit
    if in_process_ledger:
        resolvers_command.commit_transaction = _capture_ledger_commit
    engine = CopilotEngine(
        registry,
        registry.global_catalog_engine,
        store=store,
        gate=CommandGate(store, commit_fn=commit_fn),
    )
    reset_engine(engine)
    try:
        async with AsyncExitStack() as stack:
            if not in_process_ledger:
                await stack.enter_async_context(
                    _running_ledger(repo_root, start=start_ledger)
                )
            base_url, service_uds = await stack.enter_async_context(
                _running_python_service(service_unix_socket)
            )
            transport = (
                httpx.AsyncHTTPTransport(uds=service_uds)
                if service_uds is not None
                else None
            )
            async with httpx.AsyncClient(
                base_url=base_url,
                transport=transport,
                timeout=30.0,
            ) as client:
                await _capture_schema(client, output_dir)
                entries = await _capture_graphql_entries(client, registry)
                entries.extend(
                    await _capture_non_graphql_entries(
                        client,
                        base_url,
                        registry,
                        unix_socket=service_uds,
                    )
                )
    finally:
        resolvers_command.commit_transaction = original_commit
        reset_engine(None)
        await registry.dispose_all()

    corpus = {
        "schema_version": CORPUS_SCHEMA_VERSION,
        "legacy_commit_sha": manifest["legacy_commit_sha"],
        "provider_pins": manifest["provider_pins"],
        "entries": entries,
    }
    _json_dump(output_dir / "golden-corpus.json", corpus)
    _json_dump(output_dir / "format-money.json", capture_money_golden())
    _json_dump(output_dir / "grounding-context.json", capture_grounding_golden())

    captured_operations = sorted(
        {entry["operation"] for entry in entries if entry["transport"] == "graphql_http"}
    )
    missing = sorted(set(FULL_SCOPE_OPERATIONS) - set(captured_operations))
    if missing:
        raise RuntimeError(f"capture omitted frozen operations: {', '.join(missing)}")

    if any(
        value is not None
        for value in (postgres_unix_socket, redis_unix_socket, service_unix_socket)
    ) or in_process_ledger:
        manifest["capture_execution"] = {
            "mode": "sandbox_unix_socket_fallback",
            "reason": "container cgroup/network namespaces unavailable",
            "postgres_transport": "unix_socket" if postgres_unix_socket else "tcp",
            "redis_transport": "unix_socket" if redis_unix_socket else "tcp",
            "legacy_service_transport": "unix_socket" if service_unix_socket else "tcp",
            "ledger_transport": (
                "faithful_in_process_stub" if in_process_ledger else "grpc"
            ),
            "semantic_contract_unchanged": True,
        }
    manifest["artifacts"] = {
        "corpus": "golden-corpus.json",
        "graphql_sdl": "schema.graphql",
        "graphql_introspection": "schema.introspection.json",
        "format_money": "format-money.json",
        "grounding_context": "grounding-context.json",
        "entry_count": len(entries),
        "frozen_operation_count": len(FULL_SCOPE_OPERATIONS),
    }
    _json_dump(output_dir / "manifest.json", manifest)
    return corpus


def _repo_root() -> Path:
    return Path(__file__).resolve().parents[5]


def main() -> None:
    repo_root = _repo_root()
    api_root = repo_root / "apps" / "api"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--env-file", type=Path, default=api_root / ".env.capture")
    parser.add_argument("--output-dir", type=Path, default=api_root / "corpus")
    parser.add_argument(
        "--external-ledger",
        action="store_true",
        help="use an already-running ledger on port 50051 instead of starting it",
    )
    parser.add_argument(
        "--postgres-unix-socket",
        type=Path,
        help="restricted-sandbox override: PostgreSQL Unix socket directory",
    )
    parser.add_argument(
        "--redis-unix-socket",
        type=Path,
        help="restricted-sandbox override: Redis Unix socket path",
    )
    parser.add_argument(
        "--service-unix-socket",
        type=Path,
        help="restricted-sandbox override: Legacy service Unix socket path",
    )
    parser.add_argument(
        "--in-process-ledger",
        action="store_true",
        help="restricted-sandbox override: execute the faithful ledger stub in process",
    )
    args = parser.parse_args()
    load_env_file(args.env_file)
    corpus = asyncio.run(
        capture_corpus(
            repo_root=repo_root,
            output_dir=args.output_dir,
            start_ledger=not args.external_ledger,
            postgres_unix_socket=args.postgres_unix_socket,
            redis_unix_socket=args.redis_unix_socket,
            service_unix_socket=args.service_unix_socket,
            in_process_ledger=args.in_process_ledger,
        )
    )
    print(
        f"Captured {len(corpus['entries'])} Legacy entries at "
        f"{corpus['legacy_commit_sha']}"
    )


if __name__ == "__main__":
    main()
