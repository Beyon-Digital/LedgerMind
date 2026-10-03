# C08 — Evidence

Real-Postgres proofs in
`apps/core/tests-container/tests/finance_sme_reports.rs`
(testcontainers, `postgres:11-alpine` / PostgreSQL 11 — the tag
`Postgres::default()` resolves to in testcontainers-modules 0.12.1).
The lane ships no migration: the fixture applies the merged lanes'
byte-identical DDL and every test drives the public
`finance::reporting::sme::*` functions through the same
`Registry`/`ResolvedExecutionContext`/`SET LOCAL search_path` path the
commands use, asserting against raw SQL on the AR/AP + settlements +
journal tables. Fixture commands (draft+issue invoice, receipt record,
credit-note apply, refund clawback, bill + vendor payment) run through
the real `uow::execute` entry points — no report writes exist, so the
fixture path itself is the truth source.

| Proof | What it shows |
|---|---|
| `sme_aging_respects_cutoff_and_partial_allocations` | §25 cutoff-aware aging: invoice 120 receives 60 on 06-16 — aging `AS OF` 06-15 shows the full 120, `AS OF` 06-20 folds the APPLY and shows the 60 residual; post-cutoff allocations never retroactively rewrite the earlier picture. |
| `sme_aging_credit_note_allocations_respect_cutoff` | Same fold under a credit-note apply: a CN applied 06-18 leaves `AS OF` 06-17 untouched and nets into 06-20 — the event spine, not the derived `allocated_total`, is the truth. |
| `sme_aging_paginates_and_replays_under_snapshot` | §17.4: three items under `limit=2` — page 1 carries `has_more` + a minted cursor; page 2 replays the SAME captured snapshot (token's MVCC bound inside a fresh tx), no duplicates, no recompute drift, totals identical to page 1's. |
| `sme_aging_cursor_rejects_wrong_filter` | Cursor identity: a cursor minted for one filter set is `FORBIDDEN` (`cursor_*_mismatch`) on another — no silent wrong-page reads. |
| `sme_report_snapshot_is_immune_to_concurrent_posting` | §11.2 under a `RaceGate` (barrier, no sleeps): page 1 captures a snapshot; a writer issues a 4th invoice between pages; page 2 under the replayed bound shows only the original 3 items — the post-capture insert is invisible — while totals stay consistent with page 1. |
| `sme_customer_statement_reconciles` | Per-party AR statement: opening 0 → `+120` DOCUMENT_ISSUED → `−40` receipt declared → `0` APPLY → `−25` credit declared+applied → `+10` REFUND consume → closing `65.0000` — `opening + Σ lines = closing` across receipts, credits, refunds, and an allocation claw-back (the apply the clawback locks stays readable — MVCC-bound proof). |
| `sme_vendor_statement_reconciles` | AP mirror: bill + vendor payment + debit note produce the same closing algebra on the `ap_*` spine. |
| `sme_control_tie_out_clean_book` | §25 tie-out: AR control (journal lines on the `AR_CONTROL`-mapped account) minus (open-item residuals + held settlements) = `0.0000` per currency, with snapshot metadata on the report. |
| `sme_control_tie_out_detects_planted_imbalance` | A planted `book_journals` + `book_journal_lines` leg (DR 15.0000 on the AR control account) surfaces as `difference = 15.0000` — the typed report exposes both totals, never silently balances. |
| `sme_control_tie_out_unmapped_role_is_typed_gap` | §11 invariant: deleting the `AR_CONTROL` mapping turns the control row into a `TypedGap{role:"AR_CONTROL"}` — no account-name fallback, no guessed account. |
| `sme_money_snapshot_projects_with_sources` | Home money projection: cash/AR/AP/overdue figures each carry `currency` + source metadata (books/accounts/events that fed them); unmapped roles would surface as gaps. |
| `sme_reports_never_cross_currencies` | §20/currency separation: a planted EUR open item next to USD items yields two independent currency groups — USD total `100.0000`, EUR `50.0000`, never a merged `150` — plus functional equivalents only where stored postings exist. |
| `sme_reports_require_capability` | Capability gate: a reader with `ledger:read` scope succeeds; a membership lacking the scope gets `FORBIDDEN` `capability:party:read`. |

### Review-round regression proofs (Devin Review findings → fixes)

| Proof | What it shows |
|---|---|
| `sme_aging_replay_survives_item_updates` | The mutable-table witness contract: every `ar_open_items` row is superseded by a concurrent UPDATE between pages (guard-legal `row_version+1`) — page 2 under the replayed bound still emits the snapshot-era item. A naive xmin-bound loses it outright; superseded versions can never be resurrected, so witnesses (issue journal / allocation event, both append-only) are the only deterministic proof. |
| `sme_statement_includes_from_day_lines` | Statement range is inclusive of `from`: lines dated exactly on `from` emit, the opening balance folds `<= from−1` only — previously `from`-dated lines were double-counted (once in opening, once as lines). |
| `sme_statement_pages_across_groups_and_ranks` | Multi-group keyset: a party with USD+EUR books under `limit` — the merged stream interleaves groups strictly by `date|rank|group|sort_ref`, `has_more` is per-statement, page 2 resumes exactly at the last emitted key across all groups. |
| `sme_reports_book_scope_cannot_be_broadened` | `resolve_book`: a spec `book_id` that differs from the context-bound book gets `FORBIDDEN book_scope_mismatch` — the bound scope can never be widened by report args. |
| `sme_cursor_rejects_tampered_fields` | Cursor payload hardening: a minted cursor with tampered `k`/`f`/`o` (oversized, bad charset, negative) is `FORBIDDEN cursor_malformed` before it reaches SQL. |
| `sme_control_tie_out_excludes_future_dated_notes` | `held_at` future-date guard: a settlement materializing after `as_of` contributes `0` held regardless of later activity — post-cutoff closes can't pre-release residue. |
| `sme_control_tie_out_follows_note_journal_account` | Note-stamped control legs: remapping `AR_CONTROL` mid-history — the tie-out follows the account each note's issue journal actually stamped (per-note control legs), never the current mapping alone; ambiguity across >1 control leg is a `TypedGap`, not a guess. |
| `sme_releases_survive_journal_free_close` | Journal-free closes: unapply → refund-consume → `payments.reverse` with residual 0 posts NO mirror journal (`journal_id NULL` on the corrections row). The release is derived ONLY from the snapshot-visible close fact — the `settlement_corrections` row itself — dated by its `created_at` (the true close instant; never inferred from earlier companion facts). Held drops to 0 in the money snapshot and the statement still emits the `SETTLEMENT_RELEASED` line + reconciles. |
| `sme_late_note_settlement_excluded_from_replay` | Lazy settlement materialization: a credit note issued pre-snapshot whose settlement row only exists from a later apply (pre-materialize-hook shape) must not leak into the pinned page-1 replay — its issue journal is snapshot-visible but `created_command_id`'s `command_effects` (the only creation witness) are not. Page 2 closing stays at the pre-apply position; a fresh read sees the settled total. |
| `sme_corrected_payment_releases_original_advance` | `payments.correct` on an unapplied $100 receipt → $80: the CORRECTION row's `settlement_id` names the REPLACEMENT, so the closed settlement is resolved via `original_payment_id` → `payment_records.settlement_id` (insert-immutable). The original emits exactly one `SETTLEMENT_RELEASED` and closing advance is −80, not the phantom −180 double-hold. |

## Suite results (2026-10-03, `devin/c08-sme-reporting`, post-review round)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed / 0
  failed / 0 ignored** (10 binaries; the lane isn't wired into
  `mod.rs` until the controller registers it — this run proves the
  rest of the tree unchanged).
- `docker info` — server reachable (29.7.2); `SKIP_DOCKER_TESTS`
  unset — nothing skipped.
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml` — **330 passed / 0 failed / 0 ignored**
  across 37 binaries; `finance_sme_reports` alone
  **23 passed / 0 failed / 0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`
  (apps/core) — **clean**.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` —
  **clean**.
- `cargo fmt --check` (apps/core) — **clean**; the C08 sme sources +
  lane test file are verified via `rustfmt --edition 2021 --check`
  through the `#[path]`-include (the only fmt surface covering them —
  `cargo fmt` skips the unwired subtree). ~944 lines of pre-existing
  style drift in OTHER lanes' test files remain untouched (outside
  this lane's allowed paths).

## Snapshot replay — the MVCC bound reviewers should check

Paged reports replay the capture snapshot inside fresh transactions.
Three table classes, three contracts (see `contract-impact.md`):

- **Append-only tables** bind `xmin`/`xmax` with a supersede-vs-lock
  discrimination — a version dies only when a *newer* same-PK version
  is visible at the snapshot (a settlement claw-back `SELECT … FOR
  UPDATE`s the apply it reverses, stamping `xmax` with a *lock* mark —
  a naive bound loses the line).
- **Mutable fact tables** (`ar_/ap_open_items`,
  `ar_/ap_settlement_sources`, `payment_records`) are UPDATEd — a
  superseded version can never be resurrected, so reads take the
  **current** row version (every report column on them is
  insert-immutable) plus an append-only WITNESS bound to the token:
  `journal_proof`, `event_proof`, or `settlement_payment_proof`. Rows
  whose only witnesses post-date the snapshot are excluded —
  conservative, never wrong. Proven by
  `sme_aging_replay_survives_item_updates`.
- **Deletable tables** (`commercial_headers_v2`,
  `account_role_mappings`) keep classic xmax arms; the header is also
  used as an unbound `void_journal_id` pointer read where the
  journal's bound decides.
