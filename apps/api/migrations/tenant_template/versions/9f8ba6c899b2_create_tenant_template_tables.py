"""create tenant template tables

Revision ID: 9f8ba6c899b2
Revises:
Create Date: 2026-06-30 17:09:56.781685

This is the base revision of the ``tenant_template`` migration set. It creates
the per-tenant schema template (PRD §2.2): the event-sourced ledger plus the
firm-to-firm bridge messages.

All tables, constraints, and indexes are created **unqualified** (no ``schema=``
argument). The target schema is bound at apply time by ``env.py`` via
``schema_translate_map={None: <target_schema>}`` and
``version_table_schema=<target_schema>``, so the same migration applies into any
pool schema (``tenant_<uuid>``) or a silo database's ``public`` schema, each with
its own ``alembic_version`` row.

The ``uuid-ossp`` extension is enabled defensively here because the template is
applied into pool/silo databases that may not already have it. The extension is
database-scoped (created in ``public``), so ``CREATE EXTENSION IF NOT EXISTS`` is
safe and idempotent regardless of the target schema.

Money columns are exact ``NUMERIC(28, 4)`` ⇄ Python ``Decimal`` (never binary
float). Mirrors ``finops_api.db.tables`` ``tenant_metadata``.
"""
from typing import Sequence, Union

from alembic import op
import sqlalchemy as sa
from sqlalchemy.dialects import postgresql as pg


# revision identifiers, used by Alembic.
revision: str = '9f8ba6c899b2'
down_revision: Union[str, Sequence[str], None] = None
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None


def upgrade() -> None:
    """Upgrade schema: create the four template tables (unqualified)."""
    # Required for the uuid_generate_v4() server defaults below. The template
    # applies into pool/silo databases that may not yet have the extension;
    # it is database-scoped and IF NOT EXISTS makes this idempotent.
    op.execute('CREATE EXTENSION IF NOT EXISTS "uuid-ossp"')

    # events — the append-only event log (BIGSERIAL id).
    op.create_table(
        "events",
        sa.Column("id", sa.BigInteger(), autoincrement=True, nullable=False),
        sa.Column(
            "event_id",
            pg.UUID(as_uuid=True),
            server_default=sa.text("uuid_generate_v4()"),
            nullable=False,
        ),
        sa.Column("aggregate_type", sa.String(length=63), nullable=False),
        sa.Column("aggregate_id", pg.UUID(as_uuid=True), nullable=False),
        sa.Column("version", sa.Integer(), nullable=False),
        sa.Column("event_type", sa.String(length=63), nullable=False),
        sa.Column("data", pg.JSONB(), nullable=False),
        sa.Column("metadata", pg.JSONB(), nullable=False),
        sa.Column(
            "created_at",
            pg.TIMESTAMP(timezone=True),
            server_default=sa.text("NOW()"),
            nullable=False,
        ),
        sa.PrimaryKeyConstraint("id"),
        sa.UniqueConstraint("event_id"),
        sa.UniqueConstraint(
            "aggregate_id", "version", name="unique_aggregate_version"
        ),
    )
    op.create_index(
        "idx_events_search", "events", ["aggregate_id", "version"], unique=False
    )

    # chart_of_accounts — current-balance ledger accounts.
    op.create_table(
        "chart_of_accounts",
        sa.Column(
            "id",
            pg.UUID(as_uuid=True),
            server_default=sa.text("uuid_generate_v4()"),
            nullable=False,
        ),
        sa.Column("account_number", sa.String(length=31), nullable=False),
        sa.Column("account_name", sa.String(length=127), nullable=False),
        sa.Column("account_type", sa.String(length=63), nullable=False),
        sa.Column(
            "current_balance",
            sa.Numeric(precision=28, scale=4, asdecimal=True),
            server_default=sa.text("0.0000"),
            nullable=False,
        ),
        sa.Column(
            "is_active",
            sa.Boolean(),
            server_default=sa.text("TRUE"),
            nullable=False,
        ),
        sa.PrimaryKeyConstraint("id"),
        sa.UniqueConstraint("account_number"),
    )

    # projected_ledger_entries — double-entry projection rows.
    op.create_table(
        "projected_ledger_entries",
        sa.Column(
            "id",
            pg.UUID(as_uuid=True),
            server_default=sa.text("uuid_generate_v4()"),
            nullable=False,
        ),
        sa.Column("source_event_id", pg.UUID(as_uuid=True), nullable=False),
        sa.Column("journal_entry_id", pg.UUID(as_uuid=True), nullable=False),
        sa.Column("account_id", pg.UUID(as_uuid=True), nullable=False),
        sa.Column(
            "debit_amount",
            sa.Numeric(precision=28, scale=4, asdecimal=True),
            server_default=sa.text("0.0000"),
            nullable=False,
        ),
        sa.Column(
            "credit_amount",
            sa.Numeric(precision=28, scale=4, asdecimal=True),
            server_default=sa.text("0.0000"),
            nullable=False,
        ),
        sa.Column("description", sa.Text(), nullable=True),
        sa.Column("posted_at", pg.TIMESTAMP(timezone=True), nullable=False),
        sa.ForeignKeyConstraint(["account_id"], ["chart_of_accounts.id"]),
        sa.PrimaryKeyConstraint("id"),
    )
    op.create_index(
        "idx_ledger_accounts",
        "projected_ledger_entries",
        ["account_id", "posted_at"],
        unique=False,
    )

    # bridge_messages — firm-to-firm communications.
    op.create_table(
        "bridge_messages",
        sa.Column(
            "id",
            pg.UUID(as_uuid=True),
            server_default=sa.text("uuid_generate_v4()"),
            nullable=False,
        ),
        sa.Column("originating_firm_id", pg.UUID(as_uuid=True), nullable=False),
        sa.Column("sender_id", pg.UUID(as_uuid=True), nullable=False),
        sa.Column("message_body", sa.Text(), nullable=False),
        sa.Column("associated_entity_type", sa.String(length=63), nullable=True),
        sa.Column("associated_entity_id", pg.UUID(as_uuid=True), nullable=True),
        sa.Column(
            "created_at",
            pg.TIMESTAMP(timezone=True),
            server_default=sa.text("NOW()"),
            nullable=False,
        ),
        sa.PrimaryKeyConstraint("id"),
    )


def downgrade() -> None:
    """Downgrade schema: drop the template objects in reverse dependency order."""
    op.drop_table("bridge_messages")
    op.drop_index("idx_ledger_accounts", table_name="projected_ledger_entries")
    op.drop_table("projected_ledger_entries")
    op.drop_table("chart_of_accounts")
    op.drop_index("idx_events_search", table_name="events")
    op.drop_table("events")
