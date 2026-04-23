from __future__ import annotations

from alembic import op
import sqlalchemy as sa
from sqlalchemy import text

revision = "20260421_000003"
down_revision = "20260414_000002"
branch_labels = None
depends_on = None


def column_exists(table_name: str, column_name: str) -> bool:
    """Check if a column exists in a table."""
    conn = op.get_bind()
    result = conn.execute(
        text(
            f"""
            SELECT 1 FROM information_schema.columns 
            WHERE table_name='{table_name}' AND column_name='{column_name}'
        """
        )
    )
    return result.fetchone() is not None


def table_exists(table_name: str) -> bool:
    """Check if a table exists."""
    conn = op.get_bind()
    result = conn.execute(
        text(
            f"""
            SELECT 1 FROM information_schema.tables 
            WHERE table_name='{table_name}' AND table_schema='public'
        """
        )
    )
    return result.fetchone() is not None


def upgrade() -> None:
    # Add new columns to copilot_suggestions if they don't exist
    if not column_exists("copilot_suggestions", "requires_approval"):
        op.add_column(
            "copilot_suggestions",
            sa.Column(
                "requires_approval", sa.Boolean(), nullable=False, server_default="true"
            ),
        )
    if not column_exists("copilot_suggestions", "rationale"):
        op.add_column(
            "copilot_suggestions", sa.Column("rationale", sa.Text(), nullable=True)
        )
    if not column_exists("copilot_suggestions", "ai_generated"):
        op.add_column(
            "copilot_suggestions",
            sa.Column(
                "ai_generated", sa.Boolean(), nullable=False, server_default="false"
            ),
        )

    if not table_exists("ai_token_usage"):
        op.create_table(
            "ai_token_usage",
            sa.Column("id", sa.String(36), primary_key=True),
            sa.Column("org_id", sa.String(36), nullable=False, index=True),
            sa.Column("entity_id", sa.String(36), nullable=True),
            sa.Column("user_id", sa.String(36), nullable=True),
            sa.Column("feature", sa.String(64), nullable=False, index=True),
            sa.Column("provider", sa.String(64), nullable=False),
            sa.Column("model", sa.String(128), nullable=False),
            sa.Column("input_tokens", sa.Integer(), nullable=False, server_default="0"),
            sa.Column(
                "output_tokens", sa.Integer(), nullable=False, server_default="0"
            ),
            sa.Column("total_tokens", sa.Integer(), nullable=False, server_default="0"),
            sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        )

    if not table_exists("tax_filings"):
        op.create_table(
            "tax_filings",
            sa.Column("id", sa.String(36), primary_key=True),
            sa.Column("org_id", sa.String(36), nullable=False, index=True),
            sa.Column("entity_id", sa.String(36), nullable=False, index=True),
            sa.Column("jurisdiction", sa.String(32), nullable=False, index=True),
            sa.Column("period_start", sa.String(16), nullable=False),
            sa.Column("period_end", sa.String(16), nullable=False),
            sa.Column("filing_type", sa.String(32), nullable=False),
            sa.Column(
                "status",
                sa.String(32),
                nullable=False,
                server_default="draft",
                index=True,
            ),
            sa.Column("filing_data", sa.JSON(), nullable=False),
            sa.Column("filing_reference", sa.String(128), nullable=True),
            sa.Column("approver_id", sa.String(36), nullable=True),
            sa.Column("submitted_at", sa.DateTime(timezone=True), nullable=True),
            sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
            sa.Column("updated_at", sa.DateTime(timezone=True), nullable=False),
        )

    if not table_exists("ai_training_examples"):
        op.create_table(
            "ai_training_examples",
            sa.Column("id", sa.String(36), primary_key=True),
            sa.Column("module_name", sa.String(128), nullable=False, index=True),
            sa.Column("inputs", sa.JSON(), nullable=False),
            sa.Column("outputs", sa.JSON(), nullable=False),
            sa.Column(
                "quality_score", sa.Float(), nullable=False, server_default="1.0"
            ),
            sa.Column("org_id", sa.String(36), nullable=True),
            sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        )

    if not table_exists("ai_compiled_programs"):
        op.create_table(
            "ai_compiled_programs",
            sa.Column("id", sa.String(36), primary_key=True),
            sa.Column("module_name", sa.String(128), nullable=False, index=True),
            sa.Column("compiled", sa.JSON(), nullable=False),
            sa.Column(
                "is_active", sa.Boolean(), nullable=False, server_default="false"
            ),
            sa.Column("created_at", sa.DateTime(timezone=True), nullable=False),
        )


def downgrade() -> None:
    if table_exists("ai_compiled_programs"):
        op.drop_table("ai_compiled_programs")
    if table_exists("ai_training_examples"):
        op.drop_table("ai_training_examples")
    if table_exists("tax_filings"):
        op.drop_table("tax_filings")
    if table_exists("ai_token_usage"):
        op.drop_table("ai_token_usage")
    if column_exists("copilot_suggestions", "ai_generated"):
        op.drop_column("copilot_suggestions", "ai_generated")
    if column_exists("copilot_suggestions", "rationale"):
        op.drop_column("copilot_suggestions", "rationale")
    if column_exists("copilot_suggestions", "requires_approval"):
        op.drop_column("copilot_suggestions", "requires_approval")
