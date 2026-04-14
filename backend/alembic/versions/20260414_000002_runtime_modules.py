from __future__ import annotations

from alembic import op
import sqlalchemy as sa

revision = '20260414_000002'
down_revision = '20260413_000001'
branch_labels = None
depends_on = None


def upgrade() -> None:
    op.create_table(
        'read_invoices',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('entity_id', sa.String(length=36), nullable=False),
        sa.Column('invoice_number', sa.String(length=32), nullable=False),
        sa.Column('counterparty', sa.String(length=255), nullable=False),
        sa.Column('issue_date', sa.Date(), nullable=False),
        sa.Column('due_date', sa.Date(), nullable=False),
        sa.Column('line_items', sa.JSON(), nullable=False),
        sa.Column('subtotal', sa.Numeric(18, 2), nullable=False),
        sa.Column('tax_amount', sa.Numeric(18, 2), nullable=False),
        sa.Column('total', sa.Numeric(18, 2), nullable=False),
        sa.Column('paid_amount', sa.Numeric(18, 2), nullable=False),
        sa.Column('currency', sa.String(length=3), nullable=False),
        sa.Column('status', sa.String(length=32), nullable=False),
        sa.Column('notes', sa.Text(), nullable=True),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
        sa.Column('updated_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table(
        'read_payroll_runs',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('entity_id', sa.String(length=36), nullable=False),
        sa.Column('period', sa.String(length=64), nullable=False),
        sa.Column('employee_count', sa.Integer(), nullable=False),
        sa.Column('gross_total', sa.Numeric(18, 2), nullable=False),
        sa.Column('tax_withheld', sa.Numeric(18, 2), nullable=False),
        sa.Column('net_pay', sa.Numeric(18, 2), nullable=False),
        sa.Column('currency', sa.String(length=3), nullable=False),
        sa.Column('status', sa.String(length=32), nullable=False),
        sa.Column('journal_entry_id', sa.String(length=36), nullable=True),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
        sa.Column('updated_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table(
        'read_inventory_items',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('entity_id', sa.String(length=36), nullable=False),
        sa.Column('sku', sa.String(length=64), nullable=False),
        sa.Column('name', sa.String(length=255), nullable=False),
        sa.Column('quantity', sa.Integer(), nullable=False),
        sa.Column('fifo_layers', sa.JSON(), nullable=False),
        sa.Column('unit_cost', sa.Numeric(18, 2), nullable=False),
        sa.Column('total_value', sa.Numeric(18, 2), nullable=False),
        sa.Column('currency', sa.String(length=3), nullable=False),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
        sa.Column('updated_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table(
        'bank_connections',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('entity_id', sa.String(length=36), nullable=False),
        sa.Column('provider', sa.String(length=64), nullable=False),
        sa.Column('status', sa.String(length=32), nullable=False),
        sa.Column('last_sync_at', sa.DateTime(timezone=True), nullable=True),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table(
        'read_bank_transactions',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('entity_id', sa.String(length=36), nullable=False),
        sa.Column('bank_connection_id', sa.String(length=36), sa.ForeignKey('bank_connections.id'), nullable=True),
        sa.Column('date', sa.Date(), nullable=False),
        sa.Column('description', sa.String(length=255), nullable=False),
        sa.Column('amount', sa.Numeric(18, 2), nullable=False),
        sa.Column('currency', sa.String(length=3), nullable=False),
        sa.Column('category', sa.String(length=64), nullable=True),
        sa.Column('reconciliation_status', sa.String(length=32), nullable=False),
        sa.Column('matched_entry_id', sa.String(length=36), nullable=True),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
        sa.Column('updated_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table(
        'copilot_messages',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('entity_id', sa.String(length=36), nullable=False),
        sa.Column('role', sa.String(length=16), nullable=False),
        sa.Column('content', sa.Text(), nullable=False),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
    )
    op.create_table(
        'copilot_suggestions',
        sa.Column('id', sa.String(length=36), primary_key=True),
        sa.Column('entity_id', sa.String(length=36), nullable=False),
        sa.Column('type', sa.String(length=64), nullable=False),
        sa.Column('description', sa.Text(), nullable=False),
        sa.Column('payload', sa.JSON(), nullable=False),
        sa.Column('status', sa.String(length=16), nullable=False),
        sa.Column('created_at', sa.DateTime(timezone=True), nullable=False),
        sa.Column('updated_at', sa.DateTime(timezone=True), nullable=False),
    )


def downgrade() -> None:
    op.drop_table('copilot_suggestions')
    op.drop_table('copilot_messages')
    op.drop_table('read_bank_transactions')
    op.drop_table('bank_connections')
    op.drop_table('read_inventory_items')
    op.drop_table('read_payroll_runs')
    op.drop_table('read_invoices')
