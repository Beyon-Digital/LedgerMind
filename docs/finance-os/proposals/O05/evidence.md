# O05 — Evidence

Lane: `projects` — projects, budgets, recurring schedules + commitments.
Branch: `devin/o05-projects` off `finance-os/integration`. All commands run
on this branch; one cargo process at a time; shared `target/` untouched.

## Gate runs (verbatim commands + results)

### 1. `cargo fmt --check`

```
$ cd apps/core && cargo fmt --check        → clean (exit 0)
$ cd apps/core/tests-container && cargo fmt --check
```

tests-container's crate-level fmt-check reports **pre-existing** drift in
`tests/finance_agent_grounding.rs` (lines 80, 188) — that file is not in
this lane's diff and is untouched on `finance-os/integration`. Every file
this lane adds is rustfmt-clean:

```
$ for f in apps/core/src/finance/projects/*.rs \
      apps/core/tests-container/tests/finance_projects.rs; do
    rustfmt --edition 2021 --check "$f"; done    → all clean
```

### 2. `cd apps/core && CARGO_INCREMENTAL=0 cargo test` (default suite)

10 test binaries run to completion — **195 passed / 0 failed / 0 ignored**.
(The lane's module is not yet wired into `finance/mod.rs` — a
controller-owned path — so it enters the compile only through the
container test's `#[path]`-include shim; the default suite is a pure
regression gate.)

### 3. `docker info`

Docker Engine **29.7.2** — testcontainers postgres available (the suite's
`skip()` gate did not trigger: every DB-backed proof actually ran).

### 4. `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml`

Full container suite — 46 test binaries — **413 passed / 0 failed /
0 ignored**. Including `tests/finance_projects.rs`: **13 passed /
0 failed / 0 ignored** (run with `--test-threads=1` for the suite run;
also re-verified standalone 13/13 after the final lint pass).

The 13 real-DB proofs:

| test | what it proves |
|---|---|
| `racing_commitments_cannot_overspend_hard_budget` | two commits race one HARD budget behind a `tokio::sync::Barrier`; exactly one lands `SUCCEEDED`, the loser is a recorded `DENIED` receipt + `BUDGET_DENIED` event + `projects.budget_shortfall` WorkItem; headroom returns intact |
| `soft_budget_reports_overspend` | SOFT budget draws past the limit — both commits succeed, `remaining` goes negative on the row (reported, never clamped) |
| `commitment_release_restores_headroom` | RELEASE rolls committed → released and restores available headroom |
| `unpriced_time_carries_no_money` | created time entry has NULL `unit_price`/`priced_amount`/`rate_version_no` until `projects.time.price` stamps them under an APPROVED rate version; a second stamp hits the write-once row guard |
| `pnl_separates_posted_committed_forecast` | P&L projection returns three separately-labeled buckets — posted (ISSUED header via generated draft), committed (open commitment), forecast (pending occurrences + WIP) — never summed |
| `retried_occurrence_generates_no_duplicate_invoice` | generate ×2 on the same `occurrence_key` converges (`converged: true`, one `commercial_headers_v2` row, one draft) |
| `template_change_applies_prospectively` | version 2 effective 2026-02-01 prices the Feb occurrence at the new rate; the January `GENERATED` row stays frozen at version 1 / 100.0000 |
| `approval_intent_occurrence_creates_bound_approval` | APPROVAL_INTENT template mints a REQUESTED P10 approval (`operation=projects.recurring.issue`, `state=REQUESTED`) — no draft |
| `missed_occurrences_visible_and_repairable` | a `FAILED` occurrence is queryable and `projects.recurring.repair` returns it PENDING + re-enqueues the job; a subsequent generate succeeds |
| `manual_renewal_parks_template_at_term` | MANUAL renewal at term boundary → template SUSPENDED + `projects.renewal_blocked` WorkItem, no auto-run |
| `wip_evaluation_and_gated_recognition` | EVALUATION computes `wip = costs − billed`; RECOGNITION requires a bound approval (verify + consume binding); unapproved request denied; no commercial document minted — billable ≠ revenue |
| `allocation_run_distributes_pool_exactly` | FIXED_WEIGHTS driver splits a cost pool across projects by largest-remainder — exact `Decimal`, sums back to the source amount |
| `privacy_gates_worker_breakdown` | `projects.pnl.worker` (worker-level detail) requires `audit:read`; DATA_ENTRY principal is denied, owner sees per-worker rows |

### 5. Both clippy gates

```
$ cd apps/core && CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings            → exit 0
$ cd apps/core && CARGO_INCREMENTAL=0 cargo clippy \
      --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings              → exit 0
```

### 6. Canonical SQL byte-parity

```
$ cmp apps/core/src/finance/projects/migrations/tenant.sql \
      docs/finance-os/proposals/O05/migrations/m20261003_0000ALLOCATE_create_finance_projects.sql
  → identical (41 270 bytes)
```

`ddl.rs` `include_str!`s the same `tenant.sql`; the container fixture
executes `projects::ddl::TENANT_DDL` — so the proposed migration is exactly
what the tests run against.

## Shape

- `apps/core/src/finance/projects/` — 17 files, ~11.6k lines
  (`rows.rs` 3 065, `service.rs` 2 116, `types.rs` 1 727,
  `recurring.rs` 1 362, domain + digest + jobs + ddl the rest)
- `apps/core/tests-container/tests/finance_projects.rs` — 1 675 lines,
  13 tests, own `FinanceHarness` fixture (tenant + book + FY26 periods +
  chart + role mappings + parties)
- `docs/finance-os/proposals/O05/` — `registration.md`,
  `contract-impact.md`, `migrations/` proposal pair, this file
- 23 tenant tables (all `proj_`-prefixed), 10 triggers, 7 plpgsql
  functions; idempotent DDL (`IF NOT EXISTS`, `CREATE OR REPLACE`,
  `DROP TRIGGER IF EXISTS`); VARCHAR+CHECK vocab — no new PG enum types,
  no `CREATE INDEX CONCURRENTLY`
- Money: `NUMERIC(28,4)` + `Decimal` + `render::format_money` — zero
  binary floats; no journals written (`posting: None` on every envelope)

## Notes / limits

- `PR` is a single draft PR (~13.3k lines total including tests + docs)
  — under the ~10–15k ceiling as one unit; the lane did not need the
  PR-1/PR-2 split.
- `#[allow(clippy::too_many_arguments)]` on the four event-spine insert
  fns (8–15 params) — same allowance the merged procurement lane uses on
  its insert fns.
- Module is serde-free by design (documented in registration.md) —
  `Debug, Clone` derives only.
