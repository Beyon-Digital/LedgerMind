# C02 evidence — shared document calculator, numbering, immutable issue kernel

Worker lane `commercial` / resource `commercial-document-kernel` / branch
`devin/c02-document-kernel` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **167 passed / 0 failed / 0 ignored** across 8 binaries — 125 lib + 25 `finance_context_values` + **7 `finance_document_math`** + 5 `finance_properties` + 2 `golden_parity` + 3 `workspaces` (+2 empty bins) |
| `cargo test --manifest-path tests-container/Cargo.toml` | **206 passed / 0 failed / 0 ignored** across 29 binaries — every prior suite (`finance_parties` 12, `schema_diff`, `reads`, `perf_bench`, `db_routing`, `finance_workflow`, `finance_posting`, `finance_evidence`, …) plus **6 `finance_documents`** |
| `cargo clippy --all-targets -- -D warnings` | clean |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |
| `cargo fmt` | applied; `git status` shows only files inside allowed paths |

`SKIP_DOCKER_TESTS` was unset; Docker daemon running, `veil-pg`
container `Up` (postgres 17 image already present); no suite skipped —
all 6 `finance_documents` cases ran against real Postgres.

## What the math suite proves (`tests/finance_document_math.rs`)

7 deadline-free proptest properties, 256 cases each:

- **`conservation_and_determinism`** — every generated document's stated
  net/tax/gross equals the exact sum of its parts; identical inputs
  re-calculated produce byte-identical `CalculatedDocument`s, and the
  rounding residual (explicit, doc-level) never exceeds `n/2` minor
  units for `n` discounted lines — it is allocated deterministically
  largest-remainder, FIFO.
- **`exclusive_and_inclusive_share_engine_semantics`** — one calculator
  drives both modes; inclusive gross→net back-out is exact for the same
  gross the exclusive path would produce, i.e. parity between modes.
- **`doc_discount_allocates_exactly`** / **`doc_discount_percent_allocates_exactly`**
  — a doc-level flat or % discount distributes over lines so the sum of
  allocated discounts equals the input EXACTLY (no money created or
  destroyed), with the last residual unit landing deterministically.
- **`line_permutation_preserves_per_key_results`** — shuffling line
  order changes only line order: every per-line monetary result is
  stable under permutation.
- **`residuals_are_bounded_rounding_artifacts`** — residuals stay within
  half-minor-unit bounds and are never silently dropped.
- **`validation_rejects_bad_inputs`** — over-scale qty/price, negative
  or over-range discounts, empty lines → typed `DocumentError` vocab,
  never a panic.

## What the container suite proves (`tests-container/tests/finance_documents.rs`)

6 `#[tokio::test]` cases on real Postgres via the P02 harness (pool
tenant per case, `RaceGate` for concurrency — no sleeps). The module is
consumed the same way as prior unwired lanes: `#[path]`-include +
`core_lib::finance::*` shims; identical bytes ship once the controller
adds `pub mod documents;`.

- **`draft_issue_posts_atomically`** — issue stamps `ISSUED` + final
  number `INV-2026-1`, a frozen `issue_snapshot` (canonical digest =
  evidence checksum), `snapshot_object_id`, `issued_command_id`; ONE
  `book_journals` row + control + grouped-net + per-component tax CR
  lines land in the SAME transaction; the draft `commercial_lines_v2`
  rows are unchanged by issue (facts frozen, not edited in place);
  receipt replays idempotently.
- **`failed_issue_leaves_nothing_posted`** — an issue whose posting plan
  fails at step 9 (AR-control account-role mapping deleted mid-flight)
  leaves the header still `DRAFT`, un-numbered, with NO journal, NO
  evidence row, and — critically — the counter allocation rolled back:
  the next successful issue reuses `INV-2026-1`. A failed attempt never
  leaves a posted header without journals, and never burns a number.
- **`concurrent_numbering_has_no_duplicates_or_gaps`** — 8 lanes race
  issue on distinct drafts under one strict series via `RaceGate`:
  8 distinct numbers `INV-2026-1..8`, no duplicates, no gaps, exactly
  ONE `commercial_series_counters` row advanced to 8. Allocation is the
  transactional counter row — never `MAX(number)+1`.
- **`frozen_snapshot_rejects_in_place_edits`** — post-issue `draft_update`
  and `draft_discard` on the issued header are denied `FORBIDDEN`
  (`document_not_draft`); `commercial_line_taxes`/`fulfillment`/`schedules`
  rows for issued documents reject in-place mutation (guard UPDATEs
  match on `state = 'DRAFT'`, so frozen facts physically cannot move).
- **`corrections_void_and_cancel_replace`** — `document.void` marks the
  original `VOID` with `void_command_id`/`void_journal_id`/reason and a
  mirror `void-journal` leg; `document.correct` writes a corrective
  `credit_link` row keyed to the original header + command; `cancel_replace`
  creates the replacement DRAFT first (FK `corrected_by_header_id`),
  voids the original pointing at it, re-issues — all inside ONE
  `uow::execute` transaction, journals from distinct derived command ids.
- **`quote_fulfillment_and_idempotent_draft`** — non-posting kinds
  (QUOTE) draft→issue stamp immutable facts with no journal; fulfillment
  transitions `OPEN→FULFILLED` (terminal-state check precedes version
  check, so a replayed fulfill on a terminal doc is `FORBIDDEN`, never
  a masked `VERSION_CONFLICT`); `draft_create` replayed under the same
  idempotency key returns the recorded receipt without new rows.

## Authority

`document.issue` requires `INVOICE_ISSUE` (AR side) or `BILL_POST`;
`void`/`correct`/`cancel_replace` require `INVOICE_CORRECT`/`BILL_APPROVE`;
draft ops require `INVOICE_DRAFT`/`BILL_DRAFT`; series ops `POLICY_MANAGE`.
The fixture grants `COMPANY_OWNER` + `invoice:approve` — a scope-gated
issue/void/correct without `invoice:approve` fails closed (`FORBIDDEN`)
before any write.

## Known caveat (same as P05–P12, C01)

`finance_documents.rs` — like every `tests-container` suite for an
unwired lane — compiles the module via `#[path]`-include + shim because
`finance/commercial/documents` is not yet reachable through
`core_lib::finance`. The wiring line (`pub mod documents;` in
`finance/commercial/mod.rs`, `registration.md` §1) only changes which
crate name appears in `use` paths.
