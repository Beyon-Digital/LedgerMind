"""SQLAlchemy Core table definitions for the Data Persistence Foundation.

This module is the single DDL authority shared by Alembic autogeneration and any
direct DDL.  It expresses the PRD schemas as ``MetaData`` objects:

* ``global_metadata`` — the Global Catalog (PRD §2.1), bound to the
  ``global_catalog`` schema: identity, tenant routing, assignments, and internal
  direct messages.
* ``tenant_metadata`` — the per-tenant schema template (PRD §2.2), whose schema is
  bound at apply time via Alembic's ``schema_translate_map`` (added by task 4.2).

Two cross-cutting invariants govern these definitions: money is exact decimal
(``NUMERIC(28, 4)`` ⇄ Python ``Decimal``), and tenant isolation is absolute.  The
catalog tables below carry no monetary columns; the template tables (task 4.2) do.
"""

from __future__ import annotations

from sqlalchemy import (
    BigInteger,
    Boolean,
    Column,
    ForeignKey,
    Index,
    Integer,
    MetaData,
    Numeric,
    String,
    Table,
    Text,
    UniqueConstraint,
    text,
)
from sqlalchemy.dialects import postgresql as pg

# ---------------------------------------------------------------------------
# Catalog metadata (`global_catalog` schema — PRD §2.1)
# ---------------------------------------------------------------------------

global_metadata = MetaData(schema="global_catalog")

tenant_tier = pg.ENUM(
    "STARTUP_POOL",
    "ENTERPRISE_SILO",
    name="tenant_tier",
    metadata=global_metadata,
)

user_role = pg.ENUM(
    "SYSTEM_ADMIN",
    "COMPANY_OWNER",
    "FINANCE_MANAGER",
    "DATA_ENTRY",
    "EXTERNAL_AUDITOR",
    "CA_PARTNER",
    name="user_role",
    metadata=global_metadata,
)

tenants = Table(
    "tenants",
    global_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("name", String(255), nullable=False),
    Column("tier", tenant_tier, nullable=False, server_default=text("'STARTUP_POOL'")),
    # Only populated for ENTERPRISE_SILO tenants; NULL for STARTUP_POOL.
    Column("db_connection_string", Text, nullable=True),
    Column("target_schema_name", String(63), nullable=False),
    Column("region", String(31), nullable=False, server_default=text("'eastus2'")),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
)

users = Table(
    "users",
    global_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("email", String(255), nullable=False, unique=True),
    Column("password_hash", String(255), nullable=False),
    Column("first_name", String(100), nullable=False),
    Column("last_name", String(100), nullable=False),
    Column("is_active", Boolean, nullable=False, server_default=text("TRUE")),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
)

tenant_assignments = Table(
    "tenant_assignments",
    global_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column(
        "user_id",
        pg.UUID(as_uuid=True),
        ForeignKey("global_catalog.users.id", ondelete="CASCADE"),
        nullable=False,
    ),
    Column(
        "tenant_id",
        pg.UUID(as_uuid=True),
        ForeignKey("global_catalog.tenants.id", ondelete="CASCADE"),
        nullable=False,
    ),
    Column("assigned_role", user_role, nullable=False),
    Column("granted_scopes", pg.ARRAY(Text), nullable=False),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
    UniqueConstraint("user_id", "tenant_id", name="unique_user_tenant_assignment"),
    Index("idx_tenant_assignments_user", "user_id"),
)

internal_dms = Table(
    "internal_dms",
    global_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("channel_key", String(255), nullable=False, unique=True),
    Column(
        "sender_id",
        pg.UUID(as_uuid=True),
        ForeignKey("global_catalog.users.id"),
        nullable=False,
    ),
    Column(
        "recipient_id",
        pg.UUID(as_uuid=True),
        ForeignKey("global_catalog.users.id"),
        nullable=False,
    ),
    Column("encrypted_payload", Text, nullable=False),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
    Index("idx_internal_dms_channel", "channel_key"),
)

# ---------------------------------------------------------------------------
# Template metadata (per-tenant schema template — PRD §2.2)
# ---------------------------------------------------------------------------
#
# ``tenant_metadata`` carries no fixed schema: the target schema is bound at apply
# time via Alembic's ``schema_translate_map`` (``{None: <target_schema>}``), so the
# same versioned migrations apply into any pool schema or silo database's ``public``
# schema, each with its own ``alembic_version`` row.  These tables hold the
# event-sourced ledger; all monetary columns are exact ``NUMERIC(28, 4)`` ⇄ Python
# ``Decimal`` (never binary float).

tenant_metadata = MetaData()  # schema is bound at apply time via schema_translate_map

events = Table(
    "events",
    tenant_metadata,
    # BIGSERIAL — BigInteger primary key with autoincrement.
    Column("id", BigInteger, primary_key=True, autoincrement=True),
    Column(
        "event_id",
        pg.UUID(as_uuid=True),
        nullable=False,
        unique=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("aggregate_type", String(63), nullable=False),
    Column("aggregate_id", pg.UUID(as_uuid=True), nullable=False),
    Column("version", Integer, nullable=False),
    Column("event_type", String(63), nullable=False),
    Column("data", pg.JSONB, nullable=False),
    Column("metadata", pg.JSONB, nullable=False),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
    UniqueConstraint("aggregate_id", "version", name="unique_aggregate_version"),
    Index("idx_events_search", "aggregate_id", "version"),
)

chart_of_accounts = Table(
    "chart_of_accounts",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("account_number", String(31), nullable=False, unique=True),
    Column("account_name", String(127), nullable=False),
    Column("account_type", String(63), nullable=False),
    Column(
        "current_balance",
        Numeric(28, 4, asdecimal=True),
        nullable=False,
        server_default=text("0.0000"),
    ),
    Column("is_active", Boolean, nullable=False, server_default=text("TRUE")),
)

projected_ledger_entries = Table(
    "projected_ledger_entries",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("source_event_id", pg.UUID(as_uuid=True), nullable=False),
    Column("journal_entry_id", pg.UUID(as_uuid=True), nullable=False),
    Column(
        "account_id",
        pg.UUID(as_uuid=True),
        ForeignKey("chart_of_accounts.id"),
        nullable=False,
    ),
    Column(
        "debit_amount",
        Numeric(28, 4, asdecimal=True),
        nullable=False,
        server_default=text("0.0000"),
    ),
    Column(
        "credit_amount",
        Numeric(28, 4, asdecimal=True),
        nullable=False,
        server_default=text("0.0000"),
    ),
    Column("description", Text),
    Column("posted_at", pg.TIMESTAMP(timezone=True), nullable=False),
    Index("idx_ledger_accounts", "account_id", "posted_at"),
)

bridge_messages = Table(
    "bridge_messages",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("originating_firm_id", pg.UUID(as_uuid=True), nullable=False),
    Column("sender_id", pg.UUID(as_uuid=True), nullable=False),
    Column("message_body", Text, nullable=False),
    Column("associated_entity_type", String(63)),
    Column("associated_entity_id", pg.UUID(as_uuid=True)),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
)
