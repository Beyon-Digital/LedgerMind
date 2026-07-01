"""Property-based test for environment-sourced database configuration.

# Feature: data-persistence-foundation, Property 1: Configuration is fully environment-sourced

**Property:** for random environment maps over a prefix's
``HOST/PORT/DB/USER/PASSWORD``, ``load_settings`` returns a :class:`DbSettings`
whose fields and ``async_url()`` embed *exactly* those values.

    ∀ prefix ∈ {GLOBAL_CATALOG, TENANT_POOL}, ∀ host, port, db, user, password,
        with the five env vars {prefix}_HOST|PORT|DB|USER|PASSWORD set:
            s = load_settings(prefix)
            ⟹ s.host == host ∧ s.port == int(port) ∧ s.database == db
              ∧ s.user == user ∧ s.password == password
              ∧ make_url(s.async_url()) decodes back to exactly those values
              ∧ s.async_url() uses the postgresql+asyncpg driver.

Credentials (``user``/``password``) may carry URL-special characters (``@``,
``:``, ``/``, ``%``, …). ``async_url()`` builds the string via
``URL.create``, which percent-encodes those characters (e.g. ``p@ss`` →
``p%40ss``). The property therefore asserts equality against the
**parsed/decoded** URL via :func:`sqlalchemy.engine.make_url` rather than raw
substring matching, so the round-trip — not the wire encoding — is what is
checked.

**Validates: Requirements 1.2**
"""

from __future__ import annotations

import os
from collections.abc import Iterator
from contextlib import contextmanager

from hypothesis import given, settings
from hypothesis import strategies as st
from sqlalchemy.engine import make_url

from finops_api.db.config import (
    ASYNC_DRIVER,
    GLOBAL_CATALOG_PREFIX,
    TENANT_POOL_PREFIX,
    load_settings,
)

# --- Generators ----------------------------------------------------------------

# The two accepted configuration prefixes (the precondition of load_settings).
_prefixes = st.sampled_from([GLOBAL_CATALOG_PREFIX, TENANT_POOL_PREFIX])

# Hostnames: a DNS-ish alphabet with no URL delimiters and no surrounding
# whitespace, so the value survives load_settings' .strip() unchanged and
# round-trips through the URL host slot verbatim.
_hosts = st.from_regex(r"[a-z0-9][a-z0-9.\-]{0,40}", fullmatch=True)

# Database names: identifier-ish, again free of URL delimiters / whitespace.
_databases = st.from_regex(r"[A-Za-z0-9_][A-Za-z0-9_\-]{0,40}", fullmatch=True)

# Ports: only valid integer strings in canonical form. Generating from integers
# (rather than digit strings) avoids non-canonical inputs like "007" whose
# int() value would not equal the original string.
_ports = st.integers(min_value=1, max_value=65535)

# Credentials: any printable ASCII except whitespace (codepoints 33..126, i.e.
# '!'..'~'). This deliberately includes URL-special characters (@ : / % # ? & =
# + etc.) to exercise the percent-encoding/decoding round-trip. Whitespace is
# excluded so the stored value equals the env value after .strip().
_credential_chars = st.characters(min_codepoint=33, max_codepoint=126)
_credentials = st.text(alphabet=_credential_chars, min_size=1, max_size=40)


@contextmanager
def _patched_env(prefix: str, values: dict[str, str]) -> Iterator[None]:
    """Set the five ``{prefix}_*`` connection vars, restoring prior state.

    Manages ``os.environ`` directly (rather than the function-scoped
    ``monkeypatch`` fixture) so it composes cleanly with Hypothesis' repeated
    example execution without tripping the function-scoped-fixture health check.
    """
    keys = [f"{prefix}_{suffix}" for suffix in ("HOST", "PORT", "DB", "USER", "PASSWORD")]
    saved = {key: os.environ.get(key) for key in keys}
    try:
        for key, suffix in zip(keys, ("HOST", "PORT", "DB", "USER", "PASSWORD")):
            os.environ[key] = values[suffix]
        yield
    finally:
        for key in keys:
            original = saved[key]
            if original is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = original


@settings(max_examples=200)
@given(
    prefix=_prefixes,
    host=_hosts,
    port=_ports,
    database=_databases,
    user=_credentials,
    password=_credentials,
)
def test_load_settings_is_fully_environment_sourced(
    prefix: str,
    host: str,
    port: int,
    database: str,
    user: str,
    password: str,
) -> None:
    """``load_settings`` mirrors the environment into ``DbSettings`` exactly."""
    env_values = {
        "HOST": host,
        "PORT": str(port),
        "DB": database,
        "USER": user,
        "PASSWORD": password,
    }

    with _patched_env(prefix, env_values):
        loaded = load_settings(prefix)

    # 1. Every field equals exactly the value sourced from the environment.
    assert loaded.host == host
    assert loaded.port == port
    assert loaded.database == database
    assert loaded.user == user
    assert loaded.password == password

    # 2. async_url() uses the mandated async driver scheme.
    async_url = loaded.async_url()
    assert async_url.startswith(f"{ASYNC_DRIVER}://")

    # 3. The rendered URL embeds exactly those values. Compare against the
    #    parsed/decoded URL (make_url reverses the percent-encoding applied to
    #    special characters in user/password) rather than raw substrings.
    parsed = make_url(async_url)
    assert parsed.drivername == ASYNC_DRIVER
    assert parsed.host == host
    assert parsed.port == port
    assert parsed.database == database
    assert parsed.username == user
    assert parsed.password == password
