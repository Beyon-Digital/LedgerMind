from __future__ import annotations

from alembic import op
import sqlalchemy as sa

revision = '20260427_000005'
down_revision = '20260422_000004'
branch_labels = None
depends_on = None


TENANT_TABLES_WITH_ENTITY = [
    'read_accounts',
    'read_journal_entries',
    'read_invoices',
    'read_payroll_runs',
    'read_inventory_items',
    'bank_connections',
    'read_bank_transactions',
    'copilot_messages',
    'copilot_suggestions',
]


def column_exists(table_name: str, column_name: str) -> bool:
    conn = op.get_bind()
    result = conn.execute(
        sa.text(
            "SELECT 1 FROM information_schema.columns "
            "WHERE table_schema='public' AND table_name=:t AND column_name=:c"
        ),
        {'t': table_name, 'c': column_name},
    )
    return result.fetchone() is not None


def _add_org_id(table_name: str, nullable: bool = True) -> None:
    if not column_exists(table_name, 'org_id'):
        op.add_column(table_name, sa.Column('org_id', sa.String(36), nullable=nullable))
        op.create_index(f'ix_{table_name}_org_id', table_name, ['org_id'])


def _add_entity_id(table_name: str, nullable: bool = True) -> None:
    if not column_exists(table_name, 'entity_id'):
        op.add_column(table_name, sa.Column('entity_id', sa.String(36), nullable=nullable))
        op.create_index(f'ix_{table_name}_entity_id', table_name, ['entity_id'])


def upgrade() -> None:
    for table in TENANT_TABLES_WITH_ENTITY:
        _add_org_id(table)

    _add_org_id('read_journal_lines')
    _add_entity_id('read_journal_lines')

    _add_org_id('domain_events')
    _add_entity_id('domain_events')

    _add_org_id('ai_compiled_programs')
    _add_entity_id('ai_compiled_programs')

    conn = op.get_bind()

    # Backfill org_id from legal_entities for entity-scoped tables
    for table in TENANT_TABLES_WITH_ENTITY:
        conn.execute(sa.text(f"""
            UPDATE {table} t
            SET org_id = le.org_id
            FROM legal_entities le
            WHERE t.entity_id = le.id
              AND (t.org_id IS NULL OR t.org_id = '')
        """))

    # Journal lines inherit tenant scope from parent entry
    conn.execute(sa.text("""
        UPDATE read_journal_lines l
        SET org_id = e.org_id,
            entity_id = e.entity_id
        FROM read_journal_entries e
        WHERE l.entry_id = e.id
          AND (l.org_id IS NULL OR l.entity_id IS NULL)
    """))

    # Domain events: entity_id from payload metadata, org via legal_entities
    conn.execute(sa.text("""
        UPDATE domain_events
        SET entity_id = COALESCE(NULLIF(payload->>'entity_id', ''), entity_id)
        WHERE entity_id IS NULL
    """))
    conn.execute(sa.text("""
        UPDATE domain_events e
        SET org_id = le.org_id
        FROM legal_entities le
        WHERE e.entity_id = le.id
          AND (e.org_id IS NULL OR e.org_id = '')
    """))


def downgrade() -> None:
    for table in ['ai_compiled_programs', 'domain_events', 'read_journal_lines', *TENANT_TABLES_WITH_ENTITY]:
        if column_exists(table, 'org_id'):
            op.drop_column(table, 'org_id')
    for table in ['ai_compiled_programs', 'domain_events', 'read_journal_lines']:
        if column_exists(table, 'entity_id'):
            op.drop_column(table, 'entity_id')
