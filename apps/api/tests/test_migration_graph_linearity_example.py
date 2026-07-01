"""EXAMPLE test: each migration set has a single, linear revision chain.

The Data Persistence Foundation defines two independently invocable Alembic
migration sets — ``global_catalog`` and ``tenant_template`` — that must each
maintain an ordered version history in which every migration declares its
predecessor, so the full set applies in a single deterministic order
(Requirement 2.2).

This is a fast, database-free structural check. It loads each set's
:class:`~alembic.script.ScriptDirectory` straight from the ``alembic.ini``
named section (reusing the Migration_Runner's config-building approach) and
asserts that the revision graph is a strict line:

* exactly one base (a revision with no predecessor),
* exactly one head (a revision no other revision builds upon), and
* a linear predecessor chain — walking from the head to the base visits every
  revision exactly once, and no revision has more than one ``down_revision``
  (no branches, no merges).

No database is touched: :meth:`ScriptDirectory.from_config` only reads the
on-disk revision scripts.

_Validates: Requirements 2.2_
"""

from __future__ import annotations

import pytest

from alembic.script import ScriptDirectory

from finops_api.db.migration_runner import (
    _GLOBAL_CATALOG_SECTION,
    _TENANT_TEMPLATE_SECTION,
    _build_config,
)

# The two migration sets and the exact number of revisions each currently
# carries: the catalog set has its single schema-creation revision; the
# template set has its table-creation base followed by the append-only trigger
# revision.
_MIGRATION_SETS = {
    _GLOBAL_CATALOG_SECTION: 1,
    _TENANT_TEMPLATE_SECTION: 2,
}


def _down_revisions(revision) -> tuple[str, ...]:
    """Normalize a revision's ``down_revision`` into a tuple of revision ids.

    Alembic represents a revision's predecessor as ``None`` (a base), a single
    string, or a tuple of strings (a merge point). Normalizing lets us count
    predecessors uniformly to detect branches.
    """
    down = revision.down_revision
    if down is None:
        return ()
    if isinstance(down, (tuple, list)):
        return tuple(down)
    return (down,)


@pytest.mark.parametrize(
    ("section_name", "expected_revision_count"),
    list(_MIGRATION_SETS.items()),
)
def test_migration_set_has_single_linear_chain(
    section_name: str, expected_revision_count: int
) -> None:
    """Each migration set is a single base/head pair with a linear chain (Req 2.2)."""
    config = _build_config(section_name)
    script_dir = ScriptDirectory.from_config(config)

    # Exactly one base and one head: the set is a single, unbranched history.
    bases = script_dir.get_bases()
    heads = script_dir.get_heads()
    assert len(bases) == 1, (
        f"{section_name} must have exactly one base, found {bases!r}"
    )
    assert len(heads) == 1, (
        f"{section_name} must have exactly one head, found {heads!r}"
    )

    base_rev = bases[0]
    head_rev = heads[0]

    # Walk the predecessor chain from head back to base. A linear chain visits
    # every revision exactly once and never sees a revision with more than one
    # down_revision (which would be a merge / branch point).
    visited: list[str] = []
    current: str | None = head_rev
    while current is not None:
        assert current not in visited, (
            f"{section_name} revision graph is cyclic at {current}"
        )
        visited.append(current)

        revision = script_dir.get_revision(current)
        downs = _down_revisions(revision)
        assert len(downs) <= 1, (
            f"{section_name} revision {current} has multiple predecessors "
            f"{downs!r}; the chain must be linear"
        )
        current = downs[0] if downs else None

    # The walk covered every revision in the set exactly once...
    assert len(visited) == expected_revision_count, (
        f"{section_name} chain length {len(visited)} != expected "
        f"{expected_revision_count}"
    )
    # ...and terminated at the unique base.
    assert visited[-1] == base_rev, (
        f"{section_name} chain did not terminate at base {base_rev!r}; "
        f"ended at {visited[-1]!r}"
    )
