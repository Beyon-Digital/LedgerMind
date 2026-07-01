"""enforce events append-only

Revision ID: c3a7f1d2e8b4
Revises: 9f8ba6c899b2
Create Date: 2026-06-30 17:42:18.004510

This is the second revision of the ``tenant_template`` migration set. It chains
after the table-creation revision (``9f8ba6c899b2``) and installs the
append-only enforcement for the per-tenant ``events`` log (PRD §2.2, Req 5):

* ``reject_event_mutation()`` — a ``plpgsql`` trigger function that
  ``RAISE``s with ERRCODE ``restrict_violation`` for any mutation.
* ``events_append_only`` — a ``BEFORE UPDATE OR DELETE`` row trigger on
  ``events`` that executes the function, so a fresh ``INSERT`` is accepted while
  every ``UPDATE``/``DELETE`` on an existing row is rejected and the row is left
  unchanged/present (Req 5.1, 5.2, 5.3).
* ``REVOKE TRUNCATE ON events`` — defense in depth, since a ``FOR EACH ROW``
  trigger does not catch the table-level ``TRUNCATE`` operation.

**Schema targeting.** Unlike the table DDL in the base revision (which is
emitted by SQLAlchemy and rewritten by ``schema_translate_map``), the objects
here are created via raw ``op.execute`` SQL. A ``schema_translate_map`` does
**not** rewrite raw SQL strings, so the unqualified ``reject_event_mutation``
function, the ``events`` trigger target, and the ``REVOKE`` would otherwise
resolve against the connection's ambient ``search_path`` — not necessarily the
tenant's schema. To pin every object into the same schema as the ``events``
table created by ``9f8ba6c899b2``, this migration reads the target schema from
the migration context (``version_table_schema``, set by ``env.py`` to the same
validated, SQL-safe name used for ``schema_translate_map``), re-validates it
through :func:`finops_api.db.identifiers.assert_safe_schema_name`, and issues a
transaction-scoped ``SET LOCAL search_path`` before creating the objects. The
``SET LOCAL`` is confined to the migration's own transaction and is therefore
reset automatically afterward.
"""
from typing import Sequence, Union

from alembic import op

from finops_api.db.identifiers import assert_safe_schema_name


# revision identifiers, used by Alembic.
revision: str = "c3a7f1d2e8b4"
down_revision: Union[str, Sequence[str], None] = "9f8ba6c899b2"
branch_labels: Union[str, Sequence[str], None] = None
depends_on: Union[str, Sequence[str], None] = None


def _target_schema() -> str:
    """Return the validated, SQL-safe schema this migration applies into.

    The target is read from the migration context's ``version_table_schema``,
    which ``env.py`` sets to the same name bound into ``schema_translate_map``.
    It is re-validated here as the single SQL-safe gate before being
    interpolated into a raw ``SET LOCAL search_path`` statement.

    Returns:
        The validated, SQL-safe target schema name.

    Raises:
        ValueError: If no target schema is configured, or the configured name
            is not a SQL-safe PostgreSQL schema identifier.
    """
    schema = op.get_context().version_table_schema
    if not schema:
        raise ValueError(
            "tenant_template append-only migration requires a target schema; "
            "env.py must set version_table_schema (via -x schema=<name> or "
            "config.attributes['target_schema'])."
        )
    return assert_safe_schema_name(schema)


def upgrade() -> None:
    """Install the append-only trigger, function, and TRUNCATE revoke."""
    schema = _target_schema()
    # Pin unqualified object creation/resolution into the tenant's schema for
    # the duration of this migration's transaction. SET LOCAL resets at commit.
    op.execute(f'SET LOCAL search_path TO "{schema}"')

    # plpgsql function that rejects any attempted mutation with the
    # restrict_violation error code (Req 5.2, 5.3).
    op.execute(
        """
        CREATE OR REPLACE FUNCTION reject_event_mutation() RETURNS trigger AS $$
        BEGIN
            RAISE EXCEPTION 'events is append-only: % is not permitted', TG_OP
                USING ERRCODE = 'restrict_violation';
        END;
        $$ LANGUAGE plpgsql;
        """
    )

    # BEFORE UPDATE OR DELETE row trigger: INSERT is unaffected (Req 5.1),
    # every UPDATE/DELETE on an existing row is rejected (Req 5.2, 5.3).
    op.execute(
        """
        CREATE TRIGGER events_append_only
            BEFORE UPDATE OR DELETE ON events
            FOR EACH ROW EXECUTE FUNCTION reject_event_mutation();
        """
    )

    # Defense in depth: a FOR EACH ROW trigger does not fire on TRUNCATE, so
    # remove the TRUNCATE privilege as well.
    op.execute("REVOKE TRUNCATE ON events FROM PUBLIC")


def downgrade() -> None:
    """Remove the append-only enforcement and restore the TRUNCATE privilege."""
    schema = _target_schema()
    op.execute(f'SET LOCAL search_path TO "{schema}"')

    op.execute("GRANT TRUNCATE ON events TO PUBLIC")
    op.execute("DROP TRIGGER IF EXISTS events_append_only ON events")
    op.execute("DROP FUNCTION IF EXISTS reject_event_mutation()")
