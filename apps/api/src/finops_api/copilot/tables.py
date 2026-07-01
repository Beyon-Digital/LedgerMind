"""SQLAlchemy Core definitions for the ``AI_Table_Set`` (AI Copilot, spec 5).

These per-tenant tables are defined here **logically** and attached to spec-1's
``tenant_metadata`` (``finops_api.db.tables.tenant_metadata``).  This spec authors
**no migration of its own** (Req 13.1, 13.4): physical creation is owned by the
spec-1 ``Tenant_Schema_Template`` mechanism, which migrates every table registered
on ``tenant_metadata``.  Importing this module is sufficient to register the AI
tables on that shared ``MetaData`` so the template (and DB-backed test fixtures
that apply it) creates them inside each tenant schema.

Because they are attached to ``tenant_metadata`` they carry no fixed schema: the
target schema is bound at apply time via Alembic's ``schema_translate_map``
(``{None: <target_schema>}``), so unqualified access through the
``Connection_Resolver`` resolves only within the acting tenant's schema (Req 13.2).

Conventions mirror spec-1's template tables:

* primary keys are ``UUID`` with ``server_default=uuid_generate_v4()``;
* timestamps are ``TIMESTAMPTZ`` defaulting to ``NOW()``;
* JSON columns are ``JSONB``;
* **every monetary column is exact** ``NUMERIC(28, 4)`` ⇄ Python ``Decimal``
  (``asdecimal=True``), never binary float (Req 13.3, 14.1);
* ``ai_action_audit`` is treated as append-only at the application layer
  (Req 11.3) — no update/delete path exists in the store.
"""

from __future__ import annotations

from sqlalchemy import (
    Column,
    ForeignKey,
    Index,
    Integer,
    Numeric,
    String,
    Table,
    Text,
    UniqueConstraint,
    text,
)
from sqlalchemy.dialects import postgresql as pg

# Attach to spec-1's per-tenant template MetaData (schema bound at apply time).
from finops_api.db.tables import tenant_metadata

# ---------------------------------------------------------------------------
# ai_suggestions — advisory copilot outputs (Req 4)
# ---------------------------------------------------------------------------

ai_suggestions = Table(
    "ai_suggestions",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("capability", String(31), nullable=False),  # always 'SUGGESTION'
    Column("suggestion_type", String(31), nullable=False),
    Column("created_by_user_id", pg.UUID(as_uuid=True), nullable=False),
    Column("payload", pg.JSONB, nullable=False),
    # Exact decimal when the suggestion proposes an amount (Req 14.1); else NULL.
    Column("proposed_amount", Numeric(28, 4, asdecimal=True), nullable=True),
    Column("status", String(15), nullable=False, server_default=text("'PENDING'")),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
)

# ---------------------------------------------------------------------------
# ai_reconciliation_proposals — advisory bank↔system matches (Req 5)
# ---------------------------------------------------------------------------

ai_reconciliation_proposals = Table(
    "ai_reconciliation_proposals",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("bank_transaction_id", pg.UUID(as_uuid=True), nullable=False),
    Column("matched_system_entity_id", pg.UUID(as_uuid=True), nullable=False),
    # Advisory confidence score, not money.
    Column("match_confidence", Numeric(5, 4, asdecimal=True), nullable=False),
    # Exact decimal if a monetary amount is carried (Req 14.1); else NULL.
    Column("proposed_amount", Numeric(28, 4, asdecimal=True), nullable=True),
    Column("created_by_user_id", pg.UUID(as_uuid=True), nullable=False),
    Column("outcome", String(15), nullable=False, server_default=text("'PENDING'")),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
)

# ---------------------------------------------------------------------------
# ai_chat_sessions / ai_chat_turns — persisted conversational threads (Req 6)
# ---------------------------------------------------------------------------

ai_chat_sessions = Table(
    "ai_chat_sessions",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("owner_user_id", pg.UUID(as_uuid=True), nullable=False),
    Column("title", String(255)),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
)

ai_chat_turns = Table(
    "ai_chat_turns",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column(
        "session_id",
        pg.UUID(as_uuid=True),
        ForeignKey("ai_chat_sessions.id", ondelete="CASCADE"),
        nullable=False,
    ),
    Column("turn_index", Integer, nullable=False),
    # Untrusted tenant-supplied text — treated as data, never instructions.
    Column("user_message", Text, nullable=False),
    Column("assistant_answer", Text, nullable=False),
    Column("proposed_action", String(63)),
    # 'SUBMITTED' | 'AUTHORIZATION_DENIED' | 'NONE'
    Column("action_outcome", String(31)),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
    # Stable per-session ordering (Req 6.1).
    UniqueConstraint("session_id", "turn_index", name="unique_session_turn_index"),
    Index("idx_ai_chat_turns_session", "session_id", "turn_index"),
)

# ---------------------------------------------------------------------------
# ai_automation_definitions — persisted reusable workflows (Req 7)
# ---------------------------------------------------------------------------

ai_automation_definitions = Table(
    "ai_automation_definitions",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("owner_user_id", pg.UUID(as_uuid=True), nullable=False),
    Column("name", String(255), nullable=False),
    # Canonical JSONB so persist-then-read round-trips to an equal value (Req 7.5).
    Column("trigger", pg.JSONB, nullable=False),
    Column("steps", pg.JSONB, nullable=False),
    Column("action", pg.JSONB, nullable=False),
    # Scope the action requires, recorded when it maps to a command (Req 7.4).
    Column("required_scope", String(63)),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
)

# ---------------------------------------------------------------------------
# ai_automation_runs — one record per execution (Req 8)
# ---------------------------------------------------------------------------

ai_automation_runs = Table(
    "ai_automation_runs",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column(
        "definition_id",
        pg.UUID(as_uuid=True),
        ForeignKey("ai_automation_definitions.id", ondelete="CASCADE"),
        nullable=False,
    ),
    # Exactly one of SUCCEEDED | FAILED | BLOCKED at completion (Req 8.2).
    Column("status", String(15), nullable=False),
    Column("submitted_action_ref", pg.UUID(as_uuid=True)),
    Column(
        "started_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
    Column("finished_at", pg.TIMESTAMP(timezone=True)),
    Index("idx_ai_automation_runs_definition", "definition_id"),
)

# ---------------------------------------------------------------------------
# ai_action_audit — append-only attribution of every AI action (Req 11)
# ---------------------------------------------------------------------------
#
# Append-only at the application layer (Req 11.3): the AIRecordStore exposes only
# an insert path (``append_audit``) — no update/delete.  Carries no credential
# values and no full prompt/completion text (Req 12.2, 12.3): ``lm_invocation_ref``
# holds a correlation id only.

ai_action_audit = Table(
    "ai_action_audit",
    tenant_metadata,
    Column(
        "id",
        pg.UUID(as_uuid=True),
        primary_key=True,
        server_default=text("uuid_generate_v4()"),
    ),
    Column("tenant_id", pg.UUID(as_uuid=True), nullable=False),
    Column("user_id", pg.UUID(as_uuid=True), nullable=False),
    # 'SUGGESTION' | 'RECONCILIATION' | 'CHAT' | 'AUTOMATION_STEP'
    Column("capability", String(31), nullable=False),
    # 'PRODUCED' | 'COMMAND_SUBMITTED'
    Column("action_kind", String(31), nullable=False),
    # Command name when action_kind = COMMAND_SUBMITTED.
    Column("operation_ref", String(63)),
    # Correlation id for the LM call; never the prompt/completion text (Req 12.3).
    Column("lm_invocation_ref", String(63)),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
    Index("idx_ai_action_audit_tenant", "tenant_id", "created_at"),
)

# The full AI table set, in dependency order, for convenient reference. Physical
# creation is owned by the spec-1 Tenant_Schema_Template (this module authors no
# migration of its own — Req 13.1, 13.4).
AI_TABLE_SET = (
    ai_suggestions,
    ai_reconciliation_proposals,
    ai_chat_sessions,
    ai_chat_turns,
    ai_automation_definitions,
    ai_automation_runs,
    ai_action_audit,
)

__all__ = [
    "ai_suggestions",
    "ai_reconciliation_proposals",
    "ai_chat_sessions",
    "ai_chat_turns",
    "ai_automation_definitions",
    "ai_automation_runs",
    "ai_action_audit",
    "AI_TABLE_SET",
]
