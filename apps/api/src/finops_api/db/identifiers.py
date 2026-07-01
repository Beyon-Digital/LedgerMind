"""SQL-safe schema-identifier validation (the single injection gate).

Every schema name that reaches a ``CREATE SCHEMA``, a ``search_path``, or a
SQLAlchemy ``schema_translate_map`` site MUST first pass through
:func:`assert_safe_schema_name`. The validation is a pure, side-effect-free
check against the PostgreSQL identifier grammar restricted to a conservative,
quoting-free, injection-proof subset.

The accepted grammar is ``^[a-z_][a-z0-9_]{0,62}$``:

- The first character is a lowercase ASCII letter or underscore.
- Remaining characters (0..62 of them) are lowercase ASCII letters, digits, or
  underscores, capping the total length at 63 characters.
- Because every accepted character is a single ASCII byte, the 63-character cap
  is also the 63-byte PostgreSQL identifier limit (``NAMEDATALEN - 1``).

Names containing quotes, semicolons, whitespace, dots, uppercase letters, or any
other character — and names longer than 63 bytes — are rejected. Such a name can
therefore never need quoting and carries no SQL-injection vector.
"""

from __future__ import annotations

import re

__all__ = [
    "SCHEMA_NAME_PATTERN",
    "is_safe_schema_name",
    "assert_safe_schema_name",
]

#: The compiled PostgreSQL-safe schema-name grammar. ``fullmatch`` against this
#: pattern is the sole definition of "safe": a lowercase-letter-or-underscore
#: lead followed by up to 62 lowercase letters, digits, or underscores.
SCHEMA_NAME_PATTERN = re.compile(r"^[a-z_][a-z0-9_]{0,62}$")


def is_safe_schema_name(name: str) -> bool:
    """Return ``True`` iff ``name`` is a SQL-safe PostgreSQL schema identifier.

    The result is ``True`` exactly when ``name`` matches
    ``^[a-z_][a-z0-9_]{0,62}$``. Any other value — including a name with quotes,
    semicolons, whitespace, dots, uppercase letters, an empty string, or more
    than 63 characters — yields ``False``. A non-``str`` input also yields
    ``False`` rather than raising, keeping the gate total over arbitrary inputs.

    Args:
        name: The candidate schema identifier.

    Returns:
        ``True`` if ``name`` is safe to interpolate as a bare schema identifier,
        ``False`` otherwise.
    """
    if not isinstance(name, str):
        return False
    return SCHEMA_NAME_PATTERN.fullmatch(name) is not None


def assert_safe_schema_name(name: str) -> str:
    """Return ``name`` when it is SQL-safe, otherwise raise :class:`ValueError`.

    This is the only sanctioned way a schema name reaches a ``CREATE SCHEMA``,
    a ``search_path``, or a ``schema_translate_map`` site. Callers should route
    untrusted schema names through this function so that an unsafe name fails
    loudly before it can influence emitted SQL.

    Args:
        name: The candidate schema identifier.

    Returns:
        The same ``name`` unchanged when it satisfies :func:`is_safe_schema_name`.

    Raises:
        ValueError: If ``name`` is not a SQL-safe schema identifier.
    """
    if not is_safe_schema_name(name):
        raise ValueError(f"Unsafe schema name: {name!r}")
    return name
