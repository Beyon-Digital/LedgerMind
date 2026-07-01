"""create global catalog schema

Revision ID: 96fc22216c32
Revises:
Create Date: 2026-06-30 17:09:22.809538

This is the first (base) revision of the ``global_catalog`` migration set. It
materializes PRD §2.1 into the fixed ``global_catalog`` schema, exactly mirroring
``finops_api.db.tables.global_metadata``:

* enable the ``uuid-ossp`` extension (for ``uuid_generate_v4()`` server defaults);
* ensure the ``global_catalog`` schema exists (the set's ``alembic_version`` lives
  there, bound by ``env.py``);
* create the ``tenant_tier`` and ``user_role`` enums;
* create the ``tenants``, ``users``, ``tenant_assignments`` and ``internal_dms``
  tables with all constraints (``users.email`` unique,
  ``unique_user_tenant_assignment`` on ``tenant_assignments(user_id, tenant_id)``,
  ``internal_dms.channel_key`` unique) and the ``idx_tenant_assignments_user`` /
  ``idx_internal_dms_channel`` indexes.

``downgrade()`` reverses everything in dependency-safe order (tables, then enums),
leaving the extension and schema in place (both are environment-level objects that
may be shared and are created with ``IF NOT EXISTS``).
"""

from typing import Sequence, Union

import sqlalchemy as sa
from sqlalchemy.dialects import postgresql as pg

from alembic import op

# revision identifiers, used by Alembic.
revision: str = "96fc22216c32"
down_revision: Union[str, Sequence[str], None] = None
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None

# The fixed schema this migration set is bound to (PRD §2.1). Matches
# ``global_metadata = MetaData(schema="global_catalog")`` in db/tables.py.
SCHEMA = "global_catalog"

# Enum types, schema-qualified to match ``tables.py``. ``create_type=False`` keeps
# table creation from auto-emitting ``CREATE TYPE``; the types are created
# explicitly (and dropped) in dependency order below.
tenant_tier = pg.ENUM(
    "STARTUP_POOL",
    "ENTERPRISE_SILO",
    name="tenant_tier",
    schema=SCHEMA,
    create_type=False,
)

user_role = pg.ENUM(
    "SYSTEM_ADMIN",
    "COMPANY_OWNER",
    "FINANCE_MANAGER",
    "DATA_ENTRY",
    "EXTERNAL_AUDITOR",
    "CA_PARTNER",
    name="user_role",
    schema=SCHEMA,
    create_type=False,
)


def upgrade() -> None:
    """Upgrade schema."""
    bind = op.get_bind()

    # 1. uuid-ossp powers the uuid_generate_v4() server defaults below.
    op.execute('CREATE EXTENSION IF NOT EXISTS "uuid-ossp"')

    # 2. The fixed catalog schema (also where alembic_version lives).
    op.execute(f"CREATE SCHEMA IF NOT EXISTS {SCHEMA}")

    # 3. Enum types — created before the tables that reference them.
    tenant_tier.create(bind, checkfirst=True)
    user_role.create(bind, checkfirst=True)

    # 4a. tenants
    op.create_table(
        "tenants",
        sa.Column(
            "id",
            pg.UUID(as_uuid=True),
            primary_key=True,
            server_default=sa.text("uuid_generate_v4()"),
        ),
        sa.Column("name", sa.String(255), nullable=False),
        sa.Column(
            "tier",
            tenant_tier,
            nullable=False,
            server_default=sa.text("'STARTUP_POOL'"),
        ),
        # Only populated for ENTERPRISE_SILO tenants; NULL for STARTUP_POOL.
        sa.Column("db_connection_string", sa.Text, nullable=True),
        sa.Column("target_schema_name", sa.String(63), nullable=False),
        sa.Column(
            "region",
            sa.String(31),
            nullable=False,
            server_default=sa.text("'eastus2'"),
        ),
        sa.Column(
            "created_at",
            pg.TIMESTAMP(timezone=True),
            nullable=False,
            server_default=sa.text("NOW()"),
        ),
        schema=SCHEMA,
    )

    # 4b. users
    op.create_table(
        "users",
        sa.Column(
            "id",
            pg.UUID(as_uuid=True),
            primary_key=True,
            server_default=sa.text("uuid_generate_v4()"),
        ),
        sa.Column("email", sa.String(255), nullable=False, unique=True),
        sa.Column("password_hash", sa.String(255), nullable=False),
        sa.Column("first_name", sa.String(100), nullable=False),
        sa.Column("last_name", sa.String(100), nullable=False),
        sa.Column("is_active", sa.Boolean, nullable=False, server_default=sa.text("TRUE")),
        sa.Column(
            "created_at",
            pg.TIMESTAMP(timezone=True),
            nullable=False,
            server_default=sa.text("NOW()"),
        ),
        schema=SCHEMA,
    )

    # 4c. tenant_assignments
    op.create_table(
        "tenant_assignments",
        sa.Column(
            "id",
            pg.UUID(as_uuid=True),
            primary_key=True,
            server_default=sa.text("uuid_generate_v4()"),
        ),
        sa.Column(
            "user_id",
            pg.UUID(as_uuid=True),
            sa.ForeignKey(f"{SCHEMA}.users.id", ondelete="CASCADE"),
            nullable=False,
        ),
        sa.Column(
            "tenant_id",
            pg.UUID(as_uuid=True),
            sa.ForeignKey(f"{SCHEMA}.tenants.id", ondelete="CASCADE"),
            nullable=False,
        ),
        sa.Column("assigned_role", user_role, nullable=False),
        sa.Column("granted_scopes", pg.ARRAY(sa.Text), nullable=False),
        sa.Column(
            "created_at",
            pg.TIMESTAMP(timezone=True),
            nullable=False,
            server_default=sa.text("NOW()"),
        ),
        sa.UniqueConstraint("user_id", "tenant_id", name="unique_user_tenant_assignment"),
        schema=SCHEMA,
    )
    op.create_index(
        "idx_tenant_assignments_user",
        "tenant_assignments",
        ["user_id"],
        schema=SCHEMA,
    )

    # 4d. internal_dms
    op.create_table(
        "internal_dms",
        sa.Column(
            "id",
            pg.UUID(as_uuid=True),
            primary_key=True,
            server_default=sa.text("uuid_generate_v4()"),
        ),
        sa.Column("channel_key", sa.String(255), nullable=False, unique=True),
        sa.Column(
            "sender_id",
            pg.UUID(as_uuid=True),
            sa.ForeignKey(f"{SCHEMA}.users.id"),
            nullable=False,
        ),
        sa.Column(
            "recipient_id",
            pg.UUID(as_uuid=True),
            sa.ForeignKey(f"{SCHEMA}.users.id"),
            nullable=False,
        ),
        sa.Column("encrypted_payload", sa.Text, nullable=False),
        sa.Column(
            "created_at",
            pg.TIMESTAMP(timezone=True),
            nullable=False,
            server_default=sa.text("NOW()"),
        ),
        schema=SCHEMA,
    )
    op.create_index(
        "idx_internal_dms_channel",
        "internal_dms",
        ["channel_key"],
        schema=SCHEMA,
    )


def downgrade() -> None:
    """Downgrade schema."""
    bind = op.get_bind()

    # Drop in reverse dependency order: indexes + tables (children first), then
    # the enum types. The extension and schema are left in place.
    op.drop_index("idx_internal_dms_channel", table_name="internal_dms", schema=SCHEMA)
    op.drop_table("internal_dms", schema=SCHEMA)

    op.drop_index(
        "idx_tenant_assignments_user", table_name="tenant_assignments", schema=SCHEMA
    )
    op.drop_table("tenant_assignments", schema=SCHEMA)

    op.drop_table("users", schema=SCHEMA)
    op.drop_table("tenants", schema=SCHEMA)

    user_role.drop(bind, checkfirst=True)
    tenant_tier.drop(bind, checkfirst=True)
