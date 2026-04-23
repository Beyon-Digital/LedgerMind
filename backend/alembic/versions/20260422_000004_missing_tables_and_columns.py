from __future__ import annotations

from alembic import op
import sqlalchemy as sa

revision = '20260422_000004'
down_revision = '20260421_000003'
branch_labels = None
depends_on = None


def column_exists(table_name: str, column_name: str) -> bool:
    conn = op.get_bind()
    result = conn.execute(
        sa.text(
            "SELECT 1 FROM information_schema.columns "
            "WHERE table_schema='public' AND table_name=:t AND column_name=:c"
        ),
        {"t": table_name, "c": column_name},
    )
    return result.fetchone() is not None


def table_exists(table_name: str) -> bool:
    conn = op.get_bind()
    result = conn.execute(
        sa.text(
            "SELECT 1 FROM information_schema.tables "
            "WHERE table_schema='public' AND table_name=:t"
        ),
        {"t": table_name},
    )
    return result.fetchone() is not None


def upgrade() -> None:
    # ── Backfill missing columns on organisations ──────────────────────────
    for col_name, col in [
        ("legal_type",        sa.Column("legal_type",        sa.String(64),  nullable=True)),
        ("industry",          sa.Column("industry",          sa.String(64),  nullable=True)),
        ("timezone",          sa.Column("timezone",          sa.String(64),  nullable=True, server_default="UTC")),
        ("address_line1",     sa.Column("address_line1",     sa.String(255), nullable=True)),
        ("address_line2",     sa.Column("address_line2",     sa.String(255), nullable=True)),
        ("address_city",      sa.Column("address_city",      sa.String(128), nullable=True)),
        ("address_state",     sa.Column("address_state",     sa.String(128), nullable=True)),
        ("address_postcode",  sa.Column("address_postcode",  sa.String(32),  nullable=True)),
        ("tax_ids",           sa.Column("tax_ids",           sa.Text(),      nullable=True)),
        ("logo_url",          sa.Column("logo_url",          sa.String(512), nullable=True)),
        ("is_active",         sa.Column("is_active",         sa.Boolean(),   nullable=False, server_default="true")),
    ]:
        if not column_exists("organisations", col_name):
            op.add_column("organisations", col)

    # ── Backfill missing columns on legal_entities ─────────────────────────
    for col_name, col in [
        ("legal_form",               sa.Column("legal_form",               sa.String(64),  nullable=True)),
        ("industry",                 sa.Column("industry",                 sa.String(64),  nullable=True)),
        ("address_line1",            sa.Column("address_line1",            sa.String(255), nullable=True)),
        ("address_city",             sa.Column("address_city",             sa.String(128), nullable=True)),
        ("address_country",          sa.Column("address_country",          sa.String(16),  nullable=True)),
        ("tax_registration_number",  sa.Column("tax_registration_number",  sa.String(128), nullable=True)),
        ("fiscal_year_start",        sa.Column("fiscal_year_start",        sa.String(10),  nullable=True)),
        ("fiscal_year_end",          sa.Column("fiscal_year_end",          sa.String(10),  nullable=True)),
        ("is_active",                sa.Column("is_active",                sa.Boolean(),   nullable=False, server_default="true")),
    ]:
        if not column_exists("legal_entities", col_name):
            op.add_column("legal_entities", col)

    # ── Backfill missing column on users ───────────────────────────────────
    if not column_exists("users", "phone"):
        op.add_column("users", sa.Column("phone", sa.String(32), nullable=True))
        op.create_index("ix_users_phone", "users", ["phone"], unique=True)

    # ── RBAC tables ────────────────────────────────────────────────────────
    if not table_exists("permissions"):
        op.create_table(
            "permissions",
            sa.Column("id",          sa.String(36), primary_key=True),
            sa.Column("module",      sa.String(64), nullable=False),
            sa.Column("action",      sa.String(64), nullable=False),
            sa.Column("description", sa.Text(),     nullable=False, server_default=""),
            sa.UniqueConstraint("module", "action", name="uq_permission_module_action"),
        )

    if not table_exists("role_presets"):
        op.create_table(
            "role_presets",
            sa.Column("id",          sa.String(36),  primary_key=True),
            sa.Column("org_id",      sa.String(36),  sa.ForeignKey("organisations.id"), nullable=True,  index=True),
            sa.Column("name",        sa.String(128), nullable=False),
            sa.Column("description", sa.Text(),      nullable=False, server_default=""),
            sa.Column("is_system",   sa.Boolean(),   nullable=False, server_default="false"),
            sa.Column("created_at",  sa.DateTime(timezone=True), nullable=False),
        )

    if not table_exists("role_preset_permissions"):
        op.create_table(
            "role_preset_permissions",
            sa.Column("id",            sa.String(36), primary_key=True),
            sa.Column("preset_id",     sa.String(36), sa.ForeignKey("role_presets.id"),  nullable=False, index=True),
            sa.Column("permission_id", sa.String(36), sa.ForeignKey("permissions.id"),   nullable=False, index=True),
            sa.UniqueConstraint("preset_id", "permission_id", name="uq_preset_permission"),
        )

    if not table_exists("user_role_assignments"):
        op.create_table(
            "user_role_assignments",
            sa.Column("id",         sa.String(36), primary_key=True),
            sa.Column("user_id",    sa.String(36), sa.ForeignKey("users.id"),          nullable=False, index=True),
            sa.Column("org_id",     sa.String(36), sa.ForeignKey("organisations.id"),  nullable=False, index=True),
            sa.Column("entity_id",  sa.String(36), sa.ForeignKey("legal_entities.id"), nullable=True,  index=True),
            sa.Column("preset_id",  sa.String(36), sa.ForeignKey("role_presets.id"),   nullable=False, index=True),
            sa.Column("granted_by", sa.String(36), nullable=True),
            sa.Column("granted_at", sa.DateTime(timezone=True), nullable=False),
        )

    # ── Billing / subscription tables ─────────────────────────────────────
    if not table_exists("subscription_plans"):
        op.create_table(
            "subscription_plans",
            sa.Column("id",               sa.String(36),  primary_key=True),
            sa.Column("name",             sa.String(128), nullable=False),
            sa.Column("display_order",    sa.Integer(),   nullable=False, server_default="0"),
            sa.Column("billing_interval", sa.String(32),  nullable=False),
            sa.Column("amount",           sa.Integer(),   nullable=False),
            sa.Column("currency",         sa.String(3),   nullable=False, server_default="INR"),
            sa.Column("razorpay_plan_id", sa.String(128), nullable=True),
            sa.Column("feature_tier",     sa.String(64),  nullable=False, server_default="starter"),
            sa.Column("is_active",        sa.Boolean(),   nullable=False, server_default="true"),
            sa.Column("metadata_json",    sa.Text(),      nullable=True),
            sa.Column("created_at",       sa.DateTime(timezone=True), nullable=False),
        )

    if not table_exists("org_subscriptions"):
        op.create_table(
            "org_subscriptions",
            sa.Column("id",                        sa.String(36),  primary_key=True),
            sa.Column("org_id",                    sa.String(36),  sa.ForeignKey("organisations.id"),    nullable=False, index=True),
            sa.Column("plan_id",                   sa.String(36),  sa.ForeignKey("subscription_plans.id"), nullable=False, index=True),
            sa.Column("status",                    sa.String(32),  nullable=False),
            sa.Column("razorpay_subscription_id",  sa.String(128), nullable=True,  unique=True),
            sa.Column("current_period_start",      sa.DateTime(timezone=True), nullable=True),
            sa.Column("current_period_end",        sa.DateTime(timezone=True), nullable=True),
            sa.Column("trial_ends_at",             sa.DateTime(timezone=True), nullable=True),
            sa.Column("cancelled_at",              sa.DateTime(timezone=True), nullable=True),
            sa.Column("cancel_at_period_end",      sa.Boolean(),   nullable=False, server_default="false"),
            sa.Column("created_at",                sa.DateTime(timezone=True), nullable=False),
        )

    if not table_exists("payment_orders"):
        op.create_table(
            "payment_orders",
            sa.Column("id",               sa.String(36),  primary_key=True),
            sa.Column("org_id",           sa.String(36),  sa.ForeignKey("organisations.id"), nullable=False, index=True),
            sa.Column("razorpay_order_id", sa.String(128), nullable=True),
            sa.Column("payment_link_id",  sa.String(128), nullable=True),
            sa.Column("type",             sa.String(32),  nullable=False),
            sa.Column("amount",           sa.Integer(),   nullable=False),
            sa.Column("currency",         sa.String(3),   nullable=False, server_default="INR"),
            sa.Column("status",           sa.String(32),  nullable=False, server_default="pending"),
            sa.Column("idempotency_key",  sa.String(128), nullable=False, unique=True),
            sa.Column("metadata_json",    sa.Text(),      nullable=True),
            sa.Column("created_at",       sa.DateTime(timezone=True), nullable=False),
        )
        op.create_index("ix_payment_orders_idempotency_key", "payment_orders", ["idempotency_key"])

    if not table_exists("payment_events"):
        op.create_table(
            "payment_events",
            sa.Column("id",                 sa.String(36),  primary_key=True),
            sa.Column("org_id",             sa.String(36),  nullable=True, index=True),
            sa.Column("razorpay_event_id",  sa.String(128), nullable=False, unique=True),
            sa.Column("event_type",         sa.String(128), nullable=False),
            sa.Column("payload",            sa.Text(),      nullable=False),
            sa.Column("processed_at",       sa.DateTime(timezone=True), nullable=True),
            sa.Column("is_duplicate",       sa.Boolean(),   nullable=False, server_default="false"),
            sa.Column("created_at",         sa.DateTime(timezone=True), nullable=False),
        )
        op.create_index("ix_payment_events_razorpay_event_id", "payment_events", ["razorpay_event_id"])

    if not table_exists("billing_invoices"):
        op.create_table(
            "billing_invoices",
            sa.Column("id",                   sa.String(36),  primary_key=True),
            sa.Column("org_id",               sa.String(36),  sa.ForeignKey("organisations.id"),    nullable=False, index=True),
            sa.Column("subscription_id",      sa.String(36),  sa.ForeignKey("org_subscriptions.id"), nullable=True),
            sa.Column("razorpay_invoice_id",  sa.String(128), nullable=True),
            sa.Column("amount",               sa.Integer(),   nullable=False),
            sa.Column("currency",             sa.String(3),   nullable=False, server_default="INR"),
            sa.Column("status",               sa.String(32),  nullable=False, server_default="pending"),
            sa.Column("pdf_url",              sa.String(512), nullable=True),
            sa.Column("period_start",         sa.DateTime(timezone=True), nullable=True),
            sa.Column("period_end",           sa.DateTime(timezone=True), nullable=True),
            sa.Column("created_at",           sa.DateTime(timezone=True), nullable=False),
        )

    # ── Membership ─────────────────────────────────────────────────────────
    if not table_exists("organisation_memberships"):
        op.create_table(
            "organisation_memberships",
            sa.Column("id",          sa.String(36), primary_key=True),
            sa.Column("user_id",     sa.String(36), sa.ForeignKey("users.id"),          nullable=False, index=True),
            sa.Column("org_id",      sa.String(36), sa.ForeignKey("organisations.id"),  nullable=False, index=True),
            sa.Column("status",      sa.String(32), nullable=False, server_default="active"),
            sa.Column("is_default",  sa.Boolean(),  nullable=False, server_default="false"),
            sa.Column("invited_by",  sa.String(36), nullable=True),
            sa.Column("invited_at",  sa.DateTime(timezone=True), nullable=True),
            sa.Column("accepted_at", sa.DateTime(timezone=True), nullable=True),
            sa.Column("created_at",  sa.DateTime(timezone=True), nullable=False),
        )

    # ── OTP / invitations ──────────────────────────────────────────────────
    if not table_exists("otp_tokens"):
        op.create_table(
            "otp_tokens",
            sa.Column("id",          sa.String(36),  primary_key=True),
            sa.Column("target",      sa.String(255), nullable=False, index=True),
            sa.Column("purpose",     sa.String(32),  nullable=False),
            sa.Column("token_hash",  sa.Text(),      nullable=False),
            sa.Column("attempts",    sa.Integer(),   nullable=False, server_default="0"),
            sa.Column("expires_at",  sa.DateTime(timezone=True), nullable=False),
            sa.Column("used_at",     sa.DateTime(timezone=True), nullable=True),
            sa.Column("created_at",  sa.DateTime(timezone=True), nullable=False),
        )

    if not table_exists("invitations"):
        op.create_table(
            "invitations",
            sa.Column("id",          sa.String(36),  primary_key=True),
            sa.Column("org_id",      sa.String(36),  sa.ForeignKey("organisations.id"),  nullable=False, index=True),
            sa.Column("entity_id",   sa.String(36),  sa.ForeignKey("legal_entities.id"), nullable=True),
            sa.Column("email",       sa.String(255), nullable=True),
            sa.Column("phone",       sa.String(32),  nullable=True),
            sa.Column("preset_id",   sa.String(36),  sa.ForeignKey("role_presets.id"),   nullable=True),
            sa.Column("token_hash",  sa.Text(),      nullable=False),
            sa.Column("expires_at",  sa.DateTime(timezone=True), nullable=False),
            sa.Column("accepted_at", sa.DateTime(timezone=True), nullable=True),
            sa.Column("invited_by",  sa.String(36),  sa.ForeignKey("users.id"),          nullable=False, index=True),
            sa.Column("created_at",  sa.DateTime(timezone=True), nullable=False),
        )

    # ── AI / DSPy tables ───────────────────────────────────────────────────
    if not table_exists("ai_training_examples"):
        op.create_table(
            "ai_training_examples",
            sa.Column("id",           sa.String(36),  primary_key=True),
            sa.Column("module_name",  sa.String(128), nullable=False, index=True),
            sa.Column("inputs",       sa.JSON(),      nullable=False),
            sa.Column("outputs",      sa.JSON(),      nullable=False),
            sa.Column("quality_score", sa.Float(),    nullable=False, server_default="1.0"),
            sa.Column("org_id",       sa.String(36),  nullable=True),
            sa.Column("created_at",   sa.DateTime(timezone=True), nullable=False),
        )

    if not table_exists("ai_compiled_programs"):
        op.create_table(
            "ai_compiled_programs",
            sa.Column("id",           sa.String(36),  primary_key=True),
            sa.Column("module_name",  sa.String(128), nullable=False, index=True),
            sa.Column("compiled",     sa.JSON(),      nullable=False),
            sa.Column("is_active",    sa.Boolean(),   nullable=False, server_default="false"),
            sa.Column("created_at",   sa.DateTime(timezone=True), nullable=False),
        )


def downgrade() -> None:
    for tbl in [
        "ai_compiled_programs", "ai_training_examples", "invitations", "otp_tokens",
        "organisation_memberships", "billing_invoices", "payment_events", "payment_orders",
        "org_subscriptions", "subscription_plans", "user_role_assignments",
        "role_preset_permissions", "role_presets", "permissions",
    ]:
        op.drop_table(tbl)
    op.drop_index("ix_users_phone", table_name="users")
    op.drop_column("users", "phone")
    for col in ["is_active", "logo_url", "tax_ids", "address_postcode", "address_state",
                "address_city", "address_line2", "address_line1", "timezone", "industry", "legal_type"]:
        op.drop_column("organisations", col)
    for col in ["is_active", "fiscal_year_end", "fiscal_year_start", "tax_registration_number",
                "address_country", "address_city", "address_line1", "industry", "legal_form"]:
        op.drop_column("legal_entities", col)
