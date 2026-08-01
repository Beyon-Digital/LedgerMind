"""Addressable, re-applicable database fixtures for Legacy corpus capture."""

from __future__ import annotations

import uuid
from dataclasses import dataclass
from datetime import datetime, timezone
from decimal import Decimal
from typing import Final

from sqlalchemy import delete, insert, text

# Importing the copilot table module registers its seven tables on
# ``tenant_metadata``. The Legacy Alembic template predates those tables, so the
# capture fixture materializes them after applying the versioned template.
from finops_api.copilot.tables import (
    AI_TABLE_SET,
    ai_automation_definitions,
    ai_chat_sessions,
    ai_chat_turns,
    ai_reconciliation_proposals,
    ai_suggestions,
)
from finops_api.db.config import EngineRegistry
from finops_api.db.identifiers import assert_safe_schema_name
from finops_api.db.provisioning.schema_provisioner import (
    provision_startup_pool_tenant,
)
from finops_api.db.tables import (
    bridge_messages,
    chart_of_accounts,
    internal_dms,
    projected_ledger_entries,
    tenant_assignments,
    tenant_metadata,
    tenants,
    users,
)
from finops_api.vault.document_vault import tenant_documents


@dataclass(frozen=True)
class CaptureTenant:
    """Stable identity and storage coordinates for one capture tenant."""

    tenant_id: uuid.UUID
    user_id: uuid.UUID
    schema_name: str
    name: str
    email: str


TENANTS: Final[tuple[CaptureTenant, CaptureTenant]] = (
    CaptureTenant(
        tenant_id=uuid.UUID("11111111-1111-4111-8111-111111111111"),
        user_id=uuid.UUID("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"),
        schema_name="corpus_tenant_a",
        name="Corpus Tenant A",
        email="tenant-a@example.invalid",
    ),
    CaptureTenant(
        tenant_id=uuid.UUID("22222222-2222-4222-8222-222222222222"),
        user_id=uuid.UUID("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"),
        schema_name="corpus_tenant_b",
        name="Corpus Tenant B",
        email="tenant-b@example.invalid",
    ),
)

EMPTY_TWO_TENANTS = "empty_two_tenants"
CROSS_TENANT_BASELINE = "cross_tenant_baseline"
COPILOT_WORKFLOWS = "copilot_workflows"
FIXTURE_NAMES: Final[tuple[str, ...]] = (
    EMPTY_TWO_TENANTS,
    CROSS_TENANT_BASELINE,
    COPILOT_WORKFLOWS,
)

COPILOT_SUGGESTION_ID: Final[uuid.UUID] = uuid.UUID(
    "33333333-3333-4333-8333-333333333333"
)
COPILOT_ACCEPT_PROPOSAL_ID: Final[uuid.UUID] = uuid.UUID(
    "44444444-4444-4444-8444-444444444444"
)
COPILOT_REJECT_PROPOSAL_ID: Final[uuid.UUID] = uuid.UUID(
    "55555555-5555-4555-8555-555555555555"
)
COPILOT_SESSION_ID: Final[uuid.UUID] = uuid.UUID(
    "66666666-6666-4666-8666-666666666666"
)
COPILOT_TURN_ID: Final[uuid.UUID] = uuid.UUID(
    "77777777-7777-4777-8777-777777777777"
)
COPILOT_AUTOMATION_ID: Final[uuid.UUID] = uuid.UUID(
    "88888888-8888-4888-8888-888888888888"
)
COPILOT_BANK_TRANSACTION_ID: Final[uuid.UUID] = uuid.UUID(
    "99999999-9999-4999-8999-999999999999"
)
COPILOT_MATCHED_ENTITY_ID: Final[uuid.UUID] = uuid.UUID(
    "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee"
)

_CAPTURE_SCOPES: Final[list[str]] = [
    "ledger:read",
    "ledger:write",
    "invoice:approve",
]
_FIXED_TIME = datetime(2025, 1, 15, 12, 0, tzinfo=timezone.utc)


def fixture_named(name: str) -> str:
    """Validate and return an addressable fixture name."""

    if name not in FIXTURE_NAMES:
        choices = ", ".join(FIXTURE_NAMES)
        raise ValueError(f"unknown capture fixture {name!r}; choose one of: {choices}")
    return name


async def _drop_fixture_schemas(registry: EngineRegistry) -> None:
    """Remove all fixture-owned tenant schemas so re-apply starts cleanly."""

    async with registry.tenant_pool_engine.begin() as connection:
        for tenant in TENANTS:
            schema = assert_safe_schema_name(tenant.schema_name)
            await connection.execute(text(f'DROP SCHEMA IF EXISTS "{schema}" CASCADE'))


async def _reset_catalog(registry: EngineRegistry) -> None:
    """Reset the dedicated capture catalog and install stable identities."""

    async with registry.global_catalog_engine.begin() as connection:
        # The Compose databases are dedicated to capture, so clearing all
        # catalog rows is intentional and makes fixture reapplication exact.
        await connection.execute(delete(internal_dms))
        await connection.execute(delete(tenant_assignments))
        await connection.execute(delete(users))
        await connection.execute(delete(tenants))

        for tenant in TENANTS:
            await connection.execute(
                insert(tenants).values(
                    id=tenant.tenant_id,
                    name=tenant.name,
                    tier="STARTUP_POOL",
                    target_schema_name=tenant.schema_name,
                    db_connection_string=None,
                )
            )
            await connection.execute(
                insert(users).values(
                    id=tenant.user_id,
                    email=tenant.email,
                    password_hash="capture-fixture-not-a-real-password-hash",
                    first_name="Corpus",
                    last_name=tenant.name[-1],
                )
            )
            await connection.execute(
                insert(tenant_assignments).values(
                    id=uuid.uuid5(uuid.NAMESPACE_URL, f"assignment:{tenant.tenant_id}"),
                    user_id=tenant.user_id,
                    tenant_id=tenant.tenant_id,
                    assigned_role="FINANCE_MANAGER",
                    granted_scopes=list(_CAPTURE_SCOPES),
                )
            )


async def _materialize_late_legacy_tables(
    registry: EngineRegistry, tenant: CaptureTenant
) -> None:
    """Create AI and document tables omitted by the old template revision."""

    async with registry.tenant_pool_engine.connect() as connection:
        connection = await connection.execution_options(
            schema_translate_map={None: tenant.schema_name}
        )
        await connection.run_sync(
            lambda sync_connection: tenant_metadata.create_all(
                sync_connection,
                tables=list(AI_TABLE_SET),
                checkfirst=True,
            )
        )
        await connection.run_sync(
            lambda sync_connection: tenant_documents.metadata.create_all(
                sync_connection,
                tables=[tenant_documents],
                checkfirst=True,
            )
        )
        await connection.commit()


async def _provision_tenants(registry: EngineRegistry) -> None:
    """Provision both fixture tenants through the Legacy control-plane path."""

    for tenant in TENANTS:
        outcome = await provision_startup_pool_tenant(
            registry,
            registry.global_catalog_engine,
            tenant_id=tenant.tenant_id,
            schema_name=tenant.schema_name,
        )
        if not outcome.success:
            raise RuntimeError(
                f"failed to provision {tenant.schema_name}: {outcome.error}"
            )
        await _materialize_late_legacy_tables(registry, tenant)


async def _seed_cross_tenant_baseline(
    registry: EngineRegistry, tenant: CaptureTenant, ordinal: int
) -> None:
    """Seed distinct rows that make isolation and ownership observable."""

    account_id = uuid.uuid5(uuid.NAMESPACE_URL, f"account:{tenant.tenant_id}")
    source_event_id = uuid.uuid5(
        uuid.NAMESPACE_URL, f"source-event:{tenant.tenant_id}"
    )
    journal_entry_id = uuid.uuid5(
        uuid.NAMESPACE_URL, f"journal-entry:{tenant.tenant_id}"
    )
    entry_id = uuid.uuid5(uuid.NAMESPACE_URL, f"ledger-entry:{tenant.tenant_id}")
    document_id = uuid.uuid5(uuid.NAMESPACE_URL, f"document:{tenant.tenant_id}")
    bridge_id = uuid.uuid5(uuid.NAMESPACE_URL, f"bridge:{tenant.tenant_id}")

    async with registry.tenant_pool_engine.connect() as connection:
        connection = await connection.execution_options(
            schema_translate_map={None: tenant.schema_name}
        )
        await connection.execute(
            insert(chart_of_accounts).values(
                id=account_id,
                account_number=f"{1000 + ordinal}",
                account_name=f"Cash {tenant.name[-1]}",
                account_type="ASSET",
                current_balance=Decimal(f"{ordinal * 1000}.0000"),
                is_active=True,
            )
        )
        await connection.execute(
            insert(projected_ledger_entries).values(
                id=entry_id,
                source_event_id=source_event_id,
                journal_entry_id=journal_entry_id,
                account_id=account_id,
                debit_amount=Decimal(f"{ordinal * 100}.0000"),
                credit_amount=Decimal("0.0000"),
                description=f"Corpus entry for tenant {tenant.name[-1]}",
                posted_at=_FIXED_TIME,
            )
        )
        await connection.execute(
            insert(bridge_messages).values(
                id=bridge_id,
                originating_firm_id=tenant.tenant_id,
                sender_id=tenant.user_id,
                message_body=f"fixture-message-{tenant.name[-1].lower()}",
                associated_entity_type="ledger_entry",
                associated_entity_id=entry_id,
                created_at=_FIXED_TIME,
            )
        )
        await connection.execute(
            insert(tenant_documents).values(
                document_id=document_id,
                blob_container="private-documents",
                blob_path=f"{tenant.schema_name}/invoice.pdf",
                created_at=_FIXED_TIME,
            )
        )
        await connection.commit()


async def _seed_copilot_workflows(
    registry: EngineRegistry, tenant: CaptureTenant
) -> None:
    """Seed stable records required to capture every copilot read/accept flow."""

    async with registry.tenant_pool_engine.connect() as connection:
        connection = await connection.execution_options(
            schema_translate_map={None: tenant.schema_name}
        )
        await connection.execute(
            insert(ai_suggestions).values(
                id=COPILOT_SUGGESTION_ID,
                capability="SUGGESTION",
                suggestion_type="JOURNAL_ENTRY",
                created_by_user_id=tenant.user_id,
                payload={
                    "description": "Preseeded corpus journal entry",
                    "aggregate_id": "corpus-aggregate-1",
                    "expected_version": 0,
                    "lines": [
                        {
                            "account_number": "1001",
                            "debit_amount": "42.5000",
                            "credit_amount": "0.0000",
                        }
                    ],
                },
                proposed_amount=Decimal("42.5000"),
                status="PENDING",
                created_at=_FIXED_TIME,
            )
        )
        for proposal_id, bank_suffix, outcome in (
            (COPILOT_ACCEPT_PROPOSAL_ID, "accept", "PENDING"),
            (COPILOT_REJECT_PROPOSAL_ID, "reject", "PENDING"),
        ):
            await connection.execute(
                insert(ai_reconciliation_proposals).values(
                    id=proposal_id,
                    bank_transaction_id=uuid.uuid5(
                        uuid.NAMESPACE_URL, f"corpus-bank:{bank_suffix}"
                    ),
                    matched_system_entity_id=COPILOT_MATCHED_ENTITY_ID,
                    match_confidence=Decimal("0.8750"),
                    proposed_amount=Decimal("73.2500"),
                    created_by_user_id=tenant.user_id,
                    outcome=outcome,
                    created_at=_FIXED_TIME,
                )
            )
        await connection.execute(
            insert(ai_chat_sessions).values(
                id=COPILOT_SESSION_ID,
                owner_user_id=tenant.user_id,
                title="Corpus session",
                created_at=_FIXED_TIME,
            )
        )
        await connection.execute(
            insert(ai_chat_turns).values(
                id=COPILOT_TURN_ID,
                session_id=COPILOT_SESSION_ID,
                turn_index=0,
                user_message="What changed?",
                assistant_answer="The seeded ledger entry was posted.",
                proposed_action=None,
                action_outcome="NONE",
                created_at=_FIXED_TIME,
            )
        )
        await connection.execute(
            insert(ai_automation_definitions).values(
                id=COPILOT_AUTOMATION_ID,
                owner_user_id=tenant.user_id,
                name="Corpus close checklist",
                trigger={"type": "schedule", "cron": "0 18 * * 5"},
                steps=[{"module": "categorize"}, {"module": "review"}],
                action={"name": "bookManualJournalEntry"},
                required_scope="ledger:write",
                created_at=_FIXED_TIME,
            )
        )
        await connection.commit()


async def apply_fixture(name: str, registry: EngineRegistry) -> None:
    """Reconstruct a named database state exactly, safe to call repeatedly."""

    selected = fixture_named(name)
    await _drop_fixture_schemas(registry)
    await _reset_catalog(registry)
    await _provision_tenants(registry)

    if selected in {CROSS_TENANT_BASELINE, COPILOT_WORKFLOWS}:
        for ordinal, tenant in enumerate(TENANTS, start=1):
            await _seed_cross_tenant_baseline(registry, tenant, ordinal)

    if selected == COPILOT_WORKFLOWS:
        await _seed_copilot_workflows(registry, TENANTS[0])
