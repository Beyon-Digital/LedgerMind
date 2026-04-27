from __future__ import annotations

from alembic import op
import sqlalchemy as sa

revision = '20260427_000005'
down_revision = '20260422_000004'
branch_labels = None
depends_on = None


ACCOUNTING_AGGREGATE_TYPES = ('JournalEntry', 'ChartOfAccounts')


def upgrade() -> None:
    op.create_table(
        'financial_domain_events',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('aggregate_id', sa.String(length=36), nullable=False),
        sa.Column('aggregate_type', sa.String(length=100), nullable=False),
        sa.Column('event_type', sa.String(length=100), nullable=False),
        sa.Column('event_version', sa.Integer(), nullable=False),
        sa.Column('payload', sa.JSON(), nullable=False),
        sa.Column('metadata', sa.JSON(), nullable=False),
        sa.Column('occurred_at', sa.DateTime(timezone=True), nullable=False),
        sa.Column('correlation_id', sa.Text(), nullable=True),
        sa.Column('causation_id', sa.Text(), nullable=True),
        sa.Column('stream_namespace', sa.String(length=64), nullable=False, server_default='accounting'),
        sa.Column('stream_metadata', sa.JSON(), nullable=False, server_default=sa.text("'{}'::json")),
    )
    op.create_index('ix_financial_domain_events_aggregate_id', 'financial_domain_events', ['aggregate_id'])
    op.create_index('ix_financial_domain_events_aggregate_type', 'financial_domain_events', ['aggregate_type'])
    op.create_index('ix_financial_domain_events_event_type', 'financial_domain_events', ['event_type'])
    op.create_index('ix_financial_domain_events_occurred_at', 'financial_domain_events', ['occurred_at'])
    op.create_index('ix_financial_domain_events_stream_namespace', 'financial_domain_events', ['stream_namespace'])

    accounting_types = ', '.join(f"'{aggregate_type}'" for aggregate_type in ACCOUNTING_AGGREGATE_TYPES)
    op.execute(
        sa.text(
            f"""
            INSERT INTO financial_domain_events (
                id,
                aggregate_id,
                aggregate_type,
                event_type,
                event_version,
                payload,
                metadata,
                occurred_at,
                correlation_id,
                causation_id,
                stream_namespace,
                stream_metadata
            )
            SELECT
                id,
                aggregate_id,
                CONCAT('accounting.', aggregate_type),
                event_type,
                event_version,
                payload,
                metadata,
                occurred_at,
                correlation_id,
                causation_id,
                'accounting',
                '{"retention_policy":"financial-record-retention","replay_policy":"accounting-only"}'::json
            FROM domain_events
            WHERE aggregate_type IN ({accounting_types})
            """
        )
    )


def downgrade() -> None:
    op.drop_index('ix_financial_domain_events_stream_namespace', table_name='financial_domain_events')
    op.drop_index('ix_financial_domain_events_occurred_at', table_name='financial_domain_events')
    op.drop_index('ix_financial_domain_events_event_type', table_name='financial_domain_events')
    op.drop_index('ix_financial_domain_events_aggregate_type', table_name='financial_domain_events')
    op.drop_index('ix_financial_domain_events_aggregate_id', table_name='financial_domain_events')
    op.drop_table('financial_domain_events')
