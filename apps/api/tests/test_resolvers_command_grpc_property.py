"""Property test — gRPC forwarding and response mapping.

# Feature: api-graphql-and-realtime, Property 5: gRPC forwarding and response mapping

Fast, in-process property test (Hypothesis, >=100 iterations) covering the
design's **Property 5**. The downstream gRPC call is *mocked* by patching the
``commit_transaction`` name bound into
:mod:`finops_api.graphql.resolvers_command`, so no network or ledger core is
involved.

For any authorized journal-entry input and any ``CommitTransactionResponse``
(modelled here by a :class:`~finops_api.ledger_client.LedgerCommitResult`),
:func:`~finops_api.graphql.resolvers_command.resolve_book_manual_journal_entry`:

* forwards a request whose ``command_type == "BOOK_JOURNAL_ENTRY"``,
  ``tenant_id == ctx.tenant_id``, and ``user_id == ctx.user_id`` (Req 4.1);
* serializes a ``raw_json_payload`` carrying every line's
  ``debit_amount``/``credit_amount`` **byte-identical** to the client-supplied
  input strings — no float parse, rounding, or numeric coercion (Req 4.6, 12.3);
* maps the response so ``success == is_success``,
  ``aggregate_version == dynamic_version``, and ``error_details ==
  tracking_error`` on failure / ``None`` on success (Req 4.2, 4.3).

**Validates: Requirements 4.1, 4.2, 4.3, 4.6, 12.3**
"""

from __future__ import annotations

import json
from unittest.mock import patch

from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.auth import TenantContext
from finops_api.graphql_schema import JournalEntryInput, JournalLineInput
from finops_api.ledger_client import LedgerCommitResult

# >=100 iterations as required by the property; deadline disabled because the
# resolver builds/serializes a variable-length list of lines and Hypothesis
# shrinking can occasionally exceed the default per-example deadline even though
# each example is cheap (no network — commit_transaction is mocked).
_PBT_SETTINGS = settings(max_examples=200, deadline=None)

#: Arbitrary monetary strings drawn as raw text to prove byte-identical
#: passthrough: the resolver must copy them verbatim, never parsing through a
#: binary float. Includes decimal-like values and arbitrary strings alike.
_amount_strings = st.one_of(
    st.from_regex(r"-?[0-9]{1,12}\.[0-9]{1,6}", fullmatch=True),
    st.from_regex(r"-?[0-9]{1,18}", fullmatch=True),
    st.text(
        alphabet=st.characters(blacklist_categories=("Cs",)),
        min_size=0,
        max_size=16,
    ),
)


@st.composite
def journal_entry_inputs(draw: st.DrawFn) -> JournalEntryInput:
    """Draw a ``JournalEntryInput`` with string-encoded line amounts."""
    n_lines = draw(st.integers(min_value=0, max_value=5))
    lines = [
        JournalLineInput(
            account_number=draw(st.text(min_size=1, max_size=12)),
            debit_amount=draw(_amount_strings),
            credit_amount=draw(_amount_strings),
        )
        for _ in range(n_lines)
    ]
    return JournalEntryInput(
        description=draw(st.text(max_size=40)),
        value_date=draw(st.text(max_size=20)),
        lines=lines,
    )


@st.composite
def commit_results(draw: st.DrawFn) -> LedgerCommitResult:
    """Draw an arbitrary ``LedgerCommitResult`` (the mocked response).

    Models a ``CommitTransactionResponse``: a random ``is_success`` bool, a
    random ``dynamic_version`` int, and a ``tracking_error`` that is a string on
    failure and ``None`` on success — matching how the real client populates the
    result (success → ``error_details=None``).
    """
    success = draw(st.booleans())
    aggregate_version = draw(st.integers(min_value=0, max_value=2**31 - 1))
    error_details = None if success else draw(st.text(min_size=1, max_size=40))
    return LedgerCommitResult(
        success=success,
        aggregate_version=aggregate_version,
        error_details=error_details,
    )


@st.composite
def tenant_contexts(draw: st.DrawFn) -> TenantContext:
    """Draw an authorized ``TenantContext`` with arbitrary identifiers."""
    return TenantContext(
        user_id=draw(st.text(min_size=1, max_size=24)),
        tenant_id=draw(st.text(min_size=1, max_size=24)),
        schema_name=draw(st.text(min_size=1, max_size=24)),
        scopes=["ledger:write"],
    )


@_PBT_SETTINGS
@given(
    ctx=tenant_contexts(),
    entry=journal_entry_inputs(),
    result=commit_results(),
)
def test_book_manual_journal_entry_forwards_and_maps(
    ctx: TenantContext,
    entry: JournalEntryInput,
    result: LedgerCommitResult,
) -> None:
    """∀ input, response: forward correct request and map the response faithfully.

    **Validates: Requirements 4.1, 4.2, 4.3, 4.6, 12.3**
    """
    # Patch the name bound in the resolver module so no real RPC occurs; the
    # mock returns our arbitrary result and captures the kwargs it was called
    # with (Property 5 mocks ``commit_transaction``).
    with patch(
        "finops_api.graphql.resolvers_command.commit_transaction",
        return_value=result,
    ) as mock_commit:
        # Import inside the patch context so the patched name is the one used.
        from finops_api.graphql.resolvers_command import (
            resolve_book_manual_journal_entry,
        )

        status = resolve_book_manual_journal_entry(ctx, entry)

    # The resolver forwarded exactly one CommitTransaction request.
    mock_commit.assert_called_once()
    _, kwargs = mock_commit.call_args

    # Forwarding contract (Req 4.1): canonical command type and identity drawn
    # from the authenticated context, never from client-supplied fields.
    assert kwargs["command_type"] == "BOOK_JOURNAL_ENTRY"
    assert kwargs["tenant_id"] == ctx.tenant_id
    assert kwargs["user_id"] == ctx.user_id

    # Byte-identical money passthrough (Req 4.6, 12.3): each line's amounts in
    # the serialized payload equal the input strings exactly — no float parse.
    payload = json.loads(kwargs["raw_json_payload"])
    payload_lines = payload["lines"]
    assert len(payload_lines) == len(entry.lines)
    for sent, original in zip(payload_lines, entry.lines):
        assert sent["debit_amount"] == original.debit_amount
        assert isinstance(sent["debit_amount"], str)
        assert sent["credit_amount"] == original.credit_amount
        assert isinstance(sent["credit_amount"], str)
        assert sent["account_number"] == original.account_number

    # Response mapping (Req 4.2, 4.3): success/version pass through, and
    # error_details is the tracking error on failure / None on success.
    assert status.success == result.success
    assert status.aggregate_version == result.aggregate_version
    assert status.error_details == result.error_details
    if result.success:
        assert status.error_details is None
    else:
        assert status.error_details is not None
