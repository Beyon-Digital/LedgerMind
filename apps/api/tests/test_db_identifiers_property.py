"""Property-based test for SQL-safe schema-name validation.

# Feature: data-persistence-foundation, Property 3: SQL-safe schema-name validation

**Property:** for arbitrary strings, ``is_safe_schema_name`` is true iff the
PostgreSQL identifier grammar matches ``^[a-z_][a-z0-9_]{0,62}$``; names with
quotes, semicolons, whitespace, dots, or more than 63 bytes are rejected.

    ∀ strings s,
        is_safe_schema_name(s)
        ⟺ s is non-empty
          ∧ s[0] ∈ {a-z, _}
          ∧ every s[i] ∈ {a-z, 0-9, _}
          ∧ len(s) ≤ 63.

The check is verified against an **independent oracle** — a hand-written
character-class predicate that does NOT reuse the implementation's compiled
regex — so a regression in either the regex or the oracle surfaces as a
disagreement. ``assert_safe_schema_name`` is checked to agree with
``is_safe_schema_name`` (return-the-name vs. raise ``ValueError``).

**Validates: Requirements 6.1, 8.1**
"""

from __future__ import annotations

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.db.identifiers import assert_safe_schema_name, is_safe_schema_name

# The alphabets the grammar accepts, spelled out independently of the SUT regex.
_LEAD_CHARS = "abcdefghijklmnopqrstuvwxyz_"
_TAIL_CHARS = "abcdefghijklmnopqrstuvwxyz0123456789_"


def _oracle_is_safe(name: object) -> bool:
    """Independent reference predicate for a SQL-safe schema identifier.

    Re-implements the ``^[a-z_][a-z0-9_]{0,62}$`` grammar with explicit
    character-class membership checks rather than a regular expression, so it
    shares no code path with the implementation under test.
    """
    if not isinstance(name, str):
        return False
    if not (1 <= len(name) <= 63):
        return False
    if name[0] not in _LEAD_CHARS:
        return False
    return all(ch in _TAIL_CHARS for ch in name[1:])


# --- Generators ----------------------------------------------------------------

# Wholly arbitrary text: covers unicode, control chars, emptiness, and length.
_arbitrary_text = st.text(max_size=80)

# Adversarial characters that MUST cause rejection when present.
_adversarial_chars = st.sampled_from(
    ['"', "'", "`", ";", " ", "\t", "\n", "\r", ".", "-", "/", "\\", "(", ")", "$", "%", "*"]
)


@st.composite
def _adversarial_names(draw: st.DrawFn) -> str:
    """A mostly-valid identifier with one adversarial character spliced in."""
    body = draw(st.text(alphabet=_TAIL_CHARS, min_size=0, max_size=20))
    bad = draw(_adversarial_chars)
    pos = draw(st.integers(min_value=0, max_value=len(body)))
    return body[:pos] + bad + body[pos:]


# Names built only from the accepted tail alphabet (lead may or may not be valid:
# a leading digit must still be rejected, exercising the lead-char rule).
_grammar_alphabet_names = st.text(alphabet=_TAIL_CHARS, max_size=70)

# Valid-by-construction names: a valid lead followed by a valid tail.
_valid_names = st.builds(
    lambda lead, tail: lead + tail,
    st.sampled_from(list(_LEAD_CHARS)),
    st.text(alphabet=_TAIL_CHARS, max_size=62),
)

# Over-length names (> 63) from the accepted alphabet to probe the byte cap.
_overlong_names = st.builds(
    lambda lead, tail: lead + tail,
    st.sampled_from(list(_LEAD_CHARS)),
    st.text(alphabet=_TAIL_CHARS, min_size=63, max_size=120),
)

# Uppercase / leading-digit / empty edge cases woven into the arbitrary stream.
_targeted_edge_cases = st.sampled_from(
    [
        "",  # empty
        "_",  # minimal valid
        "a",  # minimal valid
        "A",  # uppercase lead — rejected
        "Tenant",  # uppercase inside — rejected
        "0abc",  # leading digit — rejected
        "9",  # lone digit — rejected
        "a" * 63,  # exactly 63 — accepted
        "a" * 64,  # 64 — rejected
        "tenant_seed",  # realistic valid
        'tenant";DROP',  # injection attempt — rejected
        "schema name",  # whitespace — rejected
        "a.b",  # dot — rejected
    ]
)

_candidate = st.one_of(
    _arbitrary_text,
    _adversarial_names(),
    _grammar_alphabet_names,
    _valid_names,
    _overlong_names,
    _targeted_edge_cases,
)


@settings(max_examples=300)
@given(_candidate)
def test_is_safe_schema_name_matches_grammar(name: str) -> None:
    """``is_safe_schema_name`` agrees with the independent grammar oracle."""
    assert is_safe_schema_name(name) == _oracle_is_safe(name)


@settings(max_examples=300)
@given(_candidate)
def test_assert_safe_schema_name_agrees_with_predicate(name: str) -> None:
    """``assert_safe_schema_name`` returns the name iff safe, else raises."""
    if is_safe_schema_name(name):
        assert assert_safe_schema_name(name) == name
    else:
        with pytest.raises(ValueError):
            assert_safe_schema_name(name)


@settings(max_examples=150)
@given(_adversarial_names())
def test_adversarial_characters_are_always_rejected(name: str) -> None:
    """Any name carrying a quote/semicolon/whitespace/dot/etc. is unsafe."""
    assert is_safe_schema_name(name) is False


@settings(max_examples=150)
@given(_overlong_names)
def test_names_over_63_bytes_are_rejected(name: str) -> None:
    """Names longer than the 63-byte PostgreSQL identifier limit are unsafe."""
    assert len(name) > 63
    assert is_safe_schema_name(name) is False
