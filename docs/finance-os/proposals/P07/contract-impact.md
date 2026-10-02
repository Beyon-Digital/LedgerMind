# P07 contract impact

Lane `kernel` / `posting-kernel`. The normative inputs were handoff §5
(error vocabulary), §6 (command contract), §18 (posting semantics +
legacy bridge) and `contracts/v1/{command-envelope,
lock-order-and-transactions, precision-and-rounding,
error-vocabulary}.md`. This note records every place the implementation
fixed a semantic choice the normative text left open, so the controller
can adjudicate at integration.

## Interpretations that became concrete

1. **The "sorted business aggregates" tier is concrete, not delegated.**
   `lock-order-and-transactions.md` lists `… period guards → sorted
   business aggregates → … → book heads` but the legacy projection
   (`apply_journal_entry`) locks account rows in *payload line order*,
   and the new `book_journal_lines` inserts take FK `FOR KEY SHARE` on
   the same account rows *after* the head advance. Without a canonical
   acquisition order, two concurrent posters deadlock on acct-FU vs
   head-FKS (proven: `concurrent_posts_to_same_book_commit` deadlocked
   before the fix). The bridge therefore takes `FOR UPDATE` on the
   posting's whole account set — sorted by `id` — **before**
   `ledger::command::commit`. Within a transaction the ledger's own
   line-order upserts and the later FK share-checks then find rows the
   tx already holds exclusively. Global order: entity profile (only
   while stamping `first_posted_at`) → accounts sorted by id →
   `book_heads` (terminal). Rationale for profile-first: nothing else in
   the codebase locks accounts before the profile, and the stamp is a
   write to the entity aggregate — it sorts at the head of the
   aggregate tier.

2. **Period gating: locks from `period_guard_for`, semantics in the
   handler.** `context::period_guard_for` deliberately takes FOR SHARE
   guards and returns the covering rows without judging state (its own
   contract note). The bridge evaluates Open *inside* the UoW handler —
   missing covering period → `PERIOD_CLOSED` (`no_covering_period:…`),
   any non-`Open` state → `ContextError::period_not_open` →
   `PERIOD_CLOSED` — before any write (§25: "no stale cached period
   check"; the guard rows are read under the lock, never cached).

3. **Effect identity scheme for produced rows.** Per §6.6/P06 the
   effect ids are `digest::effect_identity(command_id, key)` with
   handler-chosen keys: `"journal:0"` → `book_journals.id`,
   `"ledger-event:0"` → the legacy `events` row's execution identity
   (passed as `CommitCommand.execution_id`), `"journal-line:{ordinal}"`
   → `book_journal_lines.id`. Every produced row's id is derivable from
   the command identity alone — recovery never re-reads to reconstruct
   identities (§6.4). `BusinessId`s on the receipt record
   `{kind:"BOOK_JOURNAL", key:<journal_id>}` and `{kind:"LEDGER_EVENT",
   key:<event_id>}`.

4. **The legacy commit uses the SAME `command_type`.** The bridge calls
   `ledger::command::commit` with
   `ledger::projections::BOOK_JOURNAL_ENTRY` — the native path's own
   discriminator — `aggregate_id = journal:0` identity and
   `expected_version = 0` (the journal stream is created inside this
   UoW). Parity with a direct `ledger::commit` is therefore
   by-construction and additionally proven by the normalized-row diff
   test.

5. **`book_heads` is a row, not a sequence.** `head` advances via
   `INSERT … ON CONFLICT DO UPDATE SET head = head + 1 RETURNING head`
   under the row's own lock — a rolled-back post consumes no number
   (Postgres sequences can't promise that). `UNIQUE (book_id, head_seq)`
   on `book_journals` is the integrity backstop.

6. **`head_seq` naming.** The per-book commit-ordered number lives on
   `book_journals.head_seq` / `book_heads.head` — deliberately NOT named
   "journal number": display numbering schemes (per-period, per-series)
   are a later lane's concern; this column is the commit order only.

7. **Non-functional currency rejects rather than converts.** §18/E01:
   FX conversion is E01's lane. `plan::decode` rejects any line whose
   `currency` differs from the book's functional currency with
   FEATURE_UNAVAILABLE `rate_required`; the functional columns on the
   row already exist and today mirror the transaction amounts exactly.

8. **`PostingScope` reuse.** `post_journal` puts the single book into
   `envelope.posting.book_ids` and requires `scope.book_ids == [book_id]`
   plus `effective_book() == book_id` and plan/date agreement — the
   scope is the §6-declared lock set; widening it without projecting all
   members is rejected FORBIDDEN (`plan_book_mismatch` /
   `scope_book_mismatch`) pre-write.

9. **Unmapped command types cannot write.** The bridge handler gates on
   `operation == JOURNAL_POST` ("journal.post") before touching scope —
   FEATURE_UNAVAILABLE `unmapped_command_type`, before any write (§25:
   "unknown new command cannot succeed without projections").

10. **`tax` is a passthrough snapshot.** PostingLine.tax (when present)
    is forwarded into the legacy `apply_journal_entry` tax shape
    (`code/component/direction/base_amount/line_seq` +
    `registration_id?`/`jurisdiction?`) verbatim and also persisted on
    `book_journal_lines.tax_snapshot` — the kernel validates shape
    (`tax_code_required` when malformed), tax *authority* stays with the
    ledger path.

## Vocabulary — no new codes

All error paths use `contracts/v1/error-vocabulary.md` codes via
`finance::context::error` consts: `PERIOD_CLOSED`, `FORBIDDEN`,
`RESOURCE_NOT_FOUND`, `VERSION_CONFLICT` (ledger commit failure maps
here with `ledger_commit:{tracking_error}` reason),
`RETRYABLE_CONFLICT`, `DEPENDENCY_UNAVAILABLE`, `FEATURE_UNAVAILABLE`,
`UNBALANCED`/`amount_invalid:*` (via `ValueError::vocab_code()`).
`CommandError::next_action` strings reuse the §5 vocabulary actions.

## Open question for the controller

`book_journals.reversal_of` is declared NULL with no writer in this lane
(reversals are a later package — the column exists so no re-migration is
needed). If §18 intends reversals in P07, flag in review; the column and
the `journal:0`-style key scheme (`reversal:{n}`) extend without shape
changes.
