from __future__ import annotations

from alembic import op
import sqlalchemy as sa

revision = '20260413_000001'
down_revision = None
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table('organisations',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('name', sa.String(length=255), nullable=False),
        sa.Column('country_code', sa.String(length=16), nullable=False),
        sa.Column('tax_adapter', sa.String(length=64), nullable=False),
        sa.Column('subscription_tier', sa.String(length=64), nullable=False),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table('legal_entities',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('org_id', sa.String(length=36), sa.ForeignKey('organisations.id'), nullable=False),
        sa.Column('name', sa.String(length=255), nullable=False),
        sa.Column('jurisdiction', sa.String(length=32), nullable=False),
        sa.Column('base_currency', sa.String(length=3), nullable=False),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table('users',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('org_id', sa.String(length=36), sa.ForeignKey('organisations.id'), nullable=False),
        sa.Column('email', sa.String(length=255), nullable=False, unique=True),
        sa.Column('full_name', sa.String(length=255), nullable=False),
        sa.Column('password_hash', sa.Text(), nullable=False),
        sa.Column('roles', sa.Text(), nullable=False),
        sa.Column('preferred_mode', sa.String(length=16), nullable=False),
        sa.Column('is_active', sa.Boolean(), nullable=False),
        sa.Column('last_login', sa.DateTime(timezone=True), nullable=True),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table('read_accounts',
        sa.Column('id', sa.String(length=73), primary_key=True),
        sa.Column('entity_id', sa.String(length=36), nullable=False),
        sa.Column('code', sa.String(length=32), nullable=False),
        sa.Column('name', sa.String(length=255), nullable=False),
        sa.Column('type', sa.String(length=32), nullable=False),
        sa.Column('parent_code', sa.String(length=32), nullable=True),
        sa.Column('balance', sa.Numeric(18, 2), nullable=False),
        sa.Column('currency', sa.String(length=3), nullable=False),
    )
    op.create_table('read_journal_entries',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('entity_id', sa.String(length=36), nullable=False),
        sa.Column('entry_date', sa.Date(), nullable=False),
        sa.Column('description', sa.Text(), nullable=False),
        sa.Column('status', sa.String(length=16), nullable=False),
        sa.Column('total_amount', sa.Numeric(18, 2), nullable=False),
        sa.Column('currency', sa.String(length=3), nullable=False),
        sa.Column('reference', sa.String(length=255), nullable=True),
        sa.Column('created_by', sa.String(length=36), nullable=False),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table('read_journal_lines',
        sa.Column('id', sa.String(length=73), primary_key=True),
        sa.Column('entry_id', sa.String(length=36), sa.ForeignKey('read_journal_entries.id'), nullable=False),
        sa.Column('account_code', sa.String(length=32), nullable=False),
        sa.Column('account_name', sa.String(length=255), nullable=False),
        sa.Column('description', sa.Text(), nullable=True),
        sa.Column('debit', sa.Numeric(18, 2), nullable=False),
        sa.Column('credit', sa.Numeric(18, 2), nullable=False),
    )
    op.create_table('domain_events',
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
    )
    op.create_index('ix_domain_events_aggregate_id', 'domain_events', ['aggregate_id'])
    op.create_index('ix_domain_events_aggregate_type', 'domain_events', ['aggregate_type'])
    op.create_index('ix_domain_events_event_type', 'domain_events', ['event_type'])
    op.create_index('ix_domain_events_occurred_at', 'domain_events', ['occurred_at'])


def downgrade() -> None:
    op.drop_table('domain_events')
    op.drop_table('read_journal_lines')
    op.drop_table('read_journal_entries')
    op.drop_table('read_accounts')
    op.drop_table('users')
    op.drop_table('legal_entities')
    op.drop_table('organisations')
