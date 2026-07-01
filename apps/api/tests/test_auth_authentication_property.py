"""Property-based tests for the Auth_Guard's JWT authentication boundary.

Property 2: JWT authentication
    ∀ tokens ``t``, if the signature of ``t`` is invalid, then
    ``get_tenant_context(t)`` / ``_resolve_tenant_context(t)`` raises HTTP 401
    and never reaches tenant-mapping resolution.

Validates: Requirements 5.2, 5.7

The strategy below deliberately constructs *otherwise valid* token payloads —
a real subject, an ``active_tenant_context`` that is present among the
``tenant_mappings``, and a far-future ``exp`` — so that mapping resolution
*would* succeed (returning a context) if it were ever reached. By signing those
payloads with the WRONG secret (or by feeding structurally malformed garbage),
we prove the guard rejects them at the signature/decode step:

* the raised error must be HTTP 401 (a 403 or a returned context would mean the
  guard reached mapping resolution), and
* ``TenantMapping`` — only ever constructed inside the resolution loop — must
  never be instantiated.
"""

from __future__ import annotations

import os

import jwt
import pytest
from fastapi import HTTPException, status
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st

import finops_api.auth as auth_module
from finops_api.auth import JWT_ALGORITHM, JWT_SIGNING_SECRET_ENV, _resolve_tenant_context

# A timestamp far in the future so a (counterfactually) decoded token would not
# be rejected for expiry — isolating the signature as the sole failure cause.
_FAR_FUTURE_EXP = 9_999_999_999

_identifiers = st.text(
    alphabet=st.characters(min_codepoint=33, max_codepoint=126),
    min_size=1,
    max_size=24,
)


@st.composite
def _valid_payloads(draw: st.DrawFn) -> dict:
    """Build a payload that WOULD resolve to a context if the signature passed.

    The ``active_tenant_context`` is guaranteed to appear among
    ``tenant_mappings`` so that reaching resolution would yield a 200/context
    rather than a 403 — making any non-401 outcome a clear protocol violation.
    """
    active = draw(_identifiers)
    extra = draw(
        st.lists(
            st.fixed_dictionaries(
                {
                    "tenant_id": _identifiers,
                    "schema_name": st.text(max_size=12),
                    "scopes": st.lists(st.text(max_size=8), max_size=3),
                }
            ),
            max_size=3,
        )
    )
    mappings = [
        {"tenant_id": active, "schema_name": draw(st.text(max_size=12)), "scopes": []},
        *extra,
    ]
    return {
        "sub": draw(_identifiers),
        "active_tenant_context": active,
        "tenant_mappings": mappings,
        "exp": _FAR_FUTURE_EXP,
    }


@pytest.fixture(autouse=True)
def _forbid_mapping_resolution(monkeypatch: pytest.MonkeyPatch):
    """Trip-wire: fail loudly if mapping resolution is ever reached.

    ``TenantMapping`` is only ever constructed inside the BOLA resolution loop,
    so wrapping it lets us assert resolution was *not* reached for an
    invalid-signature token. Returns a callable reporting whether it was hit.
    """
    hit = {"reached": False}
    original = auth_module.TenantMapping

    def _tripwire(*args: object, **kwargs: object):
        hit["reached"] = True
        return original(*args, **kwargs)

    monkeypatch.setattr(auth_module, "TenantMapping", _tripwire)
    return hit


@settings(suppress_health_check=[HealthCheck.function_scoped_fixture])
@given(payload=_valid_payloads(), wrong_secret=_identifiers)
def test_invalid_signature_raises_401_before_resolution(
    payload: dict,
    wrong_secret: str,
    _forbid_mapping_resolution: dict,
) -> None:
    """Tokens signed with the wrong secret are rejected with 401 pre-resolution.

    Validates: Requirements 5.2, 5.7
    """
    correct_secret = os.environ[JWT_SIGNING_SECRET_ENV]
    # Constrain the input space to genuinely-invalid signatures: any secret that
    # differs from the configured one yields a signature the guard must reject.
    if wrong_secret == correct_secret:
        wrong_secret = wrong_secret + "!"

    token = jwt.encode(payload, wrong_secret, algorithm=JWT_ALGORITHM)

    with pytest.raises(HTTPException) as exc_info:
        _resolve_tenant_context(token)

    assert exc_info.value.status_code == status.HTTP_401_UNAUTHORIZED
    assert _forbid_mapping_resolution["reached"] is False


@settings(suppress_health_check=[HealthCheck.function_scoped_fixture])
@given(garbage=st.text(min_size=1, max_size=80))
def test_malformed_token_raises_401_before_resolution(
    garbage: str,
    _forbid_mapping_resolution: dict,
) -> None:
    """Structurally malformed (non-JWT) strings are rejected with 401.

    Requirement 5.2 treats malformed tokens identically to invalid signatures:
    a 401 raised before any mapping resolution.

    Validates: Requirements 5.2
    """
    # Exclude the vanishingly-rare case where random text is itself a fully
    # valid, correctly-signed JWT (three base64url segments + matching HMAC).
    correct_secret = os.environ[JWT_SIGNING_SECRET_ENV]
    try:
        jwt.decode(garbage, correct_secret, algorithms=[JWT_ALGORITHM])
    except jwt.InvalidTokenError:
        pass  # expected: this is the malformed/invalid case we want to test
    else:
        return  # accidentally-valid token: not a malformed-input example

    with pytest.raises(HTTPException) as exc_info:
        _resolve_tenant_context(garbage)

    assert exc_info.value.status_code == status.HTTP_401_UNAUTHORIZED
    assert _forbid_mapping_resolution["reached"] is False
