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

## Suite results (2026-10-03, `devin/c08-sme-reporting`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed / 0
  failed / 0 ignored** (10 binaries; the lane isn't wired into
  `mod.rs` until the controller registers it — this run proves the
  rest of the tree unchanged).
- `docker info` — server reachable (29.7.2); `SKIP_DOCKER_TESTS`
  unset — nothing skipped.
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml` — **320 passed / 0 failed / 0 ignored**
  across 37 binaries; `finance_sme_reports` alone
  **13 passed / 0 failed / 0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`
  (apps/core) — **clean**.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` —
  **clean**.
- `cargo fmt --check` (apps/core) — **clean**. The C08 files are
  rustfmt-clean; note `cargo fmt --check` inside `tests-container`
  reports ~944 lines of pre-existing style drift in OTHER lanes' test
  files (untouched — outside this lane's allowed paths; the only
  check that covers C08 sources is the `#[path]`-include, which is
  clean).

## Snapshot replay — the MVCC bound reviewers should check

Paged reports replay the capture snapshot inside fresh transactions by
binding `xmin`/`xmax` system columns (see `contract-impact.md` for the
two bound forms). Live debugging during development proved the subtlety
the bound encodes: a settlement claw-back `SELECT … FOR UPDATE`s the
apply event it reverses, stamping `xmax` with a *lock* mark — under a
naive `xmax`-bound the apply row vanishes (statements lose a line,
residual folds over-count). Heap flag bits aren't SQL-readable, so the
bound discriminates supersede-vs-lock structurally: on append-only
tables (no `DELETE` path exists) a version dies only when a *newer*
same-PK version is visible at the snapshot; on the two tables with real
deletes (`commercial_headers_v2`, `account_role_mappings`) the classic
xmax arms apply and lock-marked rows degrade conservatively. Verified
end-to-end by the reconciling statements and the concurrent-posting
test above.
