# HC09 — Measured posting/query optimization

Lane `finance-os-hard-cutover/hc09-optimization` against
`finance-os-hard-cutover/integration` @ `3d79aea`. Scope per HANDOFF §8
HC09: bounded bulk operations in the posting kernel, measured baseline →
target, canonical lock-order proof, report-query measurements, and
findings that touch shared surfaces delivered as `patches/`.

## Environment

| | |
|---|---|
| DB engine (test container) | `PostgreSQL 11.22 on x86_64-pc-linux-musl` (postgres:11-alpine image), `SELECT version()` in the run log |
| Host | Devin Linux x86_64 box, docker-in-docker testcontainers |
| Build | `CARGO_INCREMENTAL=0`, dev/test `line-tables-only` profile |
| Suite | `cargo test --manifest-path tests-container/Cargo.toml --test perf_posting` (new harness, this lane) |

## Counted surface

`db::observe::track` counts kernel row-layer statements only: every SQL
statement in `posting::bridge`/`posting::rows` was first converted to the
`observe::{query_one,query_all,execute}` helpers (identical SQL, same
binds — instrumentation only). UoW/command/auth statements around the
kernel are a fixed per-command set and are deliberately outside the count;
the numbers below are the kernel's row work per `post_journal`.

## Posting-kernel query counts — baseline → target

Baseline shape of the counted work per post:
`U (per-unique account resolves) + D (per-line dimension-set probes) +
N (per-line INSERTs) + 4 (account lock, event-id readback, head advance,
journal insert)`.

| shape | lines / distinct accts / dims | baseline stmts | target stmts | baseline db_ms | target db_ms | baseline wall_ms | target wall_ms |
|---|---|---|---|---|---|---|---|
| s2    | 2 / 2 / –   | 8    | 6 | 10  | 4  | 38  | 23 |
| s100  | 100 / 100 / – | 204  | 6 | 63  | 10 | 87  | 32 |
| s100r | 100 / 2 / –   | 106  | 6 | 28  | 6  | 43  | 17 |
| s100d | 100 / 100 / 3 sets | 304 | 7 | 44 | 10 | 58 | 22 |
| s500  | 500 / 500 / – | 1004 | 6 | 209 | 83 | 258 | 128 |

Target numbers are the committed run in `hc09-perf-posting.log`; wall and
db milliseconds vary run to run on the shared box (a second run of the
same binary measured s500 at 48 db_ms / 94 wall_ms — the statement
counts are the deterministic quantity, the latencies are point samples
under load).

Target shape: `resolve(1) + dim-verify(0|1) + lock(1) + head(1) +
journal(1) + lines(1) + event-id(1)` — flat in journal size; the
`measured_bulk_queries` test asserts the per-post count stays ≤ 8
(bounded, not a per-line multiple) across all five shapes.

Changes that produced it, all inside `posting/`:

1. `resolve_accounts`: one `WHERE account_number = ANY($1::varchar[])`
   fetch for the plan's distinct numbers, then the identical plan-order
   walk emitting the same first-error tokens
   (`chart_of_accounts:<n>` not_found / `account_inactive:<n>`) — verified
   by the test's missing-account-at-ordinal-1 and at-ordinal-99 cases.
2. `verify_dimension_sets`: one `id = ANY($1::uuid[]) AND entity_id = $2`
   fetch over the plan's distinct set ids, then the same plan-order walk —
   the first missing set still raises `dimension_sets` not_found on the
   same line.
3. `rows::insert_journal_lines`: multi-row `VALUES` insert in chunks of
   500 (16 binds/row → ≤8000 params, far under the 65535 protocol limit),
   identical column order and per-position casts to the single-row
   statement it replaces; rows listed in plan order so stored `ordinal`s
   are unchanged. `insert_journal_line` remains as a 1-row specialization
   for `finance/migration/backfill.rs`.

Semantics preserved: same events, payloads, receipts, error codes and
first-error ordering, same written row order and ordinals, same
transaction boundaries — any error still aborts the whole insert, so
denied/failed posts leave no residue (asserted).

## Lock order and concurrency — `contention_invariants`

Canonical posting order inside the UoW (contract
`lock-order-and-transactions.md`): authorization fence → covering-period
evaluation → business aggregates `FOR UPDATE` sorted by `id`
(`lock_accounts_sorted`, one statement) → ledger commit (receipt, append)
→ `book_heads` advance (the documented tail of the lock order) →
`book_journals`/`book_journal_lines` inserts.

Race test: 6 concurrent lanes × 30 lines each, overlapping account
windows, released on a gate; `pg_stat_activity` sampled at 10 ms during
the race.

| | |
|---|---|
| lanes | 6 |
| lock-waiter samples | 18–24 observed |
| max simultaneous waiters | 5 (transient — serialization point is the single head row) |
| deadlocks | 0 — all six posts `Committed` |
| book head | 1..6 gapless |
| per-lane wall_ms | 27–164 ms |

Sorted account locks mean two lanes touching the same accounts acquire
them in the same order regardless of journal content; the only mutual
serialization point is `advance_book_head`, by design.

## Canonical read measurements — `canonical_reads_measured`

Fixture: 300 journals × 100 lines = 30 000 `book_journal_lines` over a
520-account chart, `migration_state='ACTIVE'` (canonical reads — the
harness's `map_existing_tenant` seeds `MAPPED`, which resolves to the
legacy lane; the fixture flips ACTIVE to exercise the canonical
fragments). Report statement counts are flat in paging depth:

| read | statements | db_ms |
|---|---|---|
| `trial_balance` @30k lines | 2 | 29–63 |
| `account_ledger_page` ×6 pages (keyset) | 3 each, flat | ≤5 |
| `ledger_page` ×4 pages of 500 (keyset) | 1 each, flat | see plan below |
| `overview` | 4 | 53 |
| `trial_balance` on empty tenant | 2, 520 rows, all `0.0000`, balanced | 4–9 |

Measured plans (full `EXPLAIN (ANALYZE, BUFFERS)` text in the run log,
`docs/finance-os/hard-cutover/evidence/hc09-perf-posting.log`):

- **`account_activity`** (trial-balance feed): hash join over all 30k
  lines is cheap; the correlated `balance_expr` SubPlan runs 520 bitmap
  index scans on `idx_book_journal_lines_account` — 18 361 of ~19 000
  buffer hits, i.e. ~97 % of the query's I/O. Whole-book seq scan is the
  optimal aggregate path here; the subquery-per-row is the measured cost.
- **`account_ledger_page`**: bitmap on `idx_book_journal_lines_account` +
  small sort + journal hash join — 0.3 ms per page; flat at depth.
- **`ledger_page`** (whole-book keyset): 30k-line seq scan + top-N heapsort
  per page — 32 ms @30k rows. No `(book_id, posted_at, id)` index exists
  (the legacy lane got `idx_ledger_posted_id` from `m20260929_000110`;
  the canonical table never gained its counterpart).
- Tenant isolation: the empty-tenant fixture returns 520 zero rows, 2
  statements, balanced — no cross-tenant bleed on an absent book.

## Findings routed to shared surfaces (patches/)

1. `patches/hc09-0001-posting-line-keyset-indexes.patch` — additive
   tenant migration `m20261005_000152_posting_line_keyset_indexes`
   creating `idx_book_journal_lines_book_posted (book_id, posted_at, id)`
   and `idx_book_journal_lines_account_posted (account_id, posted_at, id)`
   via `CREATE INDEX IF NOT EXISTS` (idempotent, `schema_diff` is
   fixture ⊆ actual so goldens stay clean; module `posting/migrations/
   tenant.sql` untouched — it stays byte-identical to `000117`). Ordinal
   000152 is the next free number at branch time; rename on collision.
   Expected: eliminates `ledger_page`'s 30k seq-scan + sort per page.
2. `balance_expr` correlated subquery (controller-owned
   `accounting/canonical.rs` + `accounting/service.rs`): replace the
   per-account-row scalar subquery with one `GROUP BY` join over the
   book's lines — the measured 520-eval SubPlan (97 % of buffers)
   collapses into the aggregate the query already computes. Same result
   set and `format_money` rendering; no index needed.
3. `event_id_for_execution` re-read (controller-owned `uow.rs`/
   `command.rs`): `CommitOutcome` could carry the appended `event_id`
   verbatim — saves the one `metadata->>'execution_id'` readback per
   post (−1 counted statement → 5–6/post). Semantics unchanged; the
   event is appended inside the same transaction.
4. Fixture note for other lanes: `identity::map_existing_tenant` seeds
   `legal_entity_profile.migration_state='MAPPED'`; canonical-lane reads
   need an explicit `UPDATE … SET migration_state='ACTIVE'` — tests that
   skip this silently measure the legacy lane.
5. Legacy projector parity note: `ledger/projections.rs
   apply_journal_entry` has the same per-line resolution shape; measured
   but not optimized — the legacy lane retires under the cutover, so the
   spend is bounded by the deprecation, not worth a patch.

## Commands

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml \
  --test perf_posting -- --nocapture --test-threads 1
# 3 passed: measured_bulk_queries, contention_invariants,
#           canonical_reads_measured   (run log: hc09-perf-posting.log)
```

## Gate — all green on the lane commit

| command | result |
|---|---|
| `CARGO_INCREMENTAL=0 cargo check --lib` | clean |
| `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` | clean |
| `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |
| `CARGO_INCREMENTAL=0 cargo test` | 200 executed, 0 failed, 0 ignored |
| `python3 ../../scripts/run-suite-counted.py --min-executed 500 --max-ignored 0 --timeout-seconds 5400 -- cargo test --locked --manifest-path tests-container/Cargo.toml` | **FINANCE-GATE-PASS** — 64 test binaries, 610 executed, 0 failed, 0 ignored, 551 s |

`SKIP_DOCKER_TESTS` unset; every container proof ran against real
postgres:11-alpine instances.
